use std::sync::{Arc, atomic::Ordering};
use std::time::Instant;

use base64::Engine;
use beambench_core::import_pdf::PDF_INPUT_LIMIT;
use beambench_core::{Asset, AssetId, AssetMediaType, ObjectData, Project, ProjectObject};
use beambench_service::ops::imports;
use beambench_service::{ServiceContext, ServiceResult};
use uuid::Uuid;

use beambench_service::ops::workflows::project::parse_id;

pub fn detect_asset_media_type(file_path: &str, bytes: &[u8]) -> Result<AssetMediaType, String> {
    if let Some(ext) = std::path::Path::new(file_path)
        .extension()
        .and_then(|ext| ext.to_str())
        .and_then(AssetMediaType::from_extension)
    {
        return Ok(ext);
    }

    match image::guess_format(bytes).map_err(|e| format!("Failed to detect image format: {e}"))? {
        image::ImageFormat::Png => Ok(AssetMediaType::Png),
        image::ImageFormat::Jpeg => Ok(AssetMediaType::Jpeg),
        image::ImageFormat::Bmp => Ok(AssetMediaType::Bmp),
        image::ImageFormat::Gif => Ok(AssetMediaType::Gif),
        image::ImageFormat::Tiff => Ok(AssetMediaType::Tiff),
        image::ImageFormat::WebP => Ok(AssetMediaType::Webp),
        image::ImageFormat::Tga => Ok(AssetMediaType::Tga),
        other => Err(format!("Unsupported image format: {other:?}")),
    }
}

fn absolute_source_path(file_path: &str) -> Option<String> {
    std::fs::canonicalize(file_path)
        .ok()
        .and_then(|path| path.to_str().map(ToOwned::to_owned))
}

pub fn effective_raster_asset_key(project: &Project, object: &ProjectObject) -> Option<String> {
    let data = project
        .resolve_clone(object)
        .map(|resolved| resolved.data)
        .unwrap_or_else(|| object.data.clone());
    match data {
        ObjectData::RasterImage { asset_key, .. } => Some(asset_key),
        _ => None,
    }
}

fn project_references_asset_key(project: &Project, asset_key: &str) -> bool {
    project
        .objects
        .iter()
        .any(|object| effective_raster_asset_key(project, object).as_deref() == Some(asset_key))
}

pub fn looks_like_svg(bytes: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    let trimmed = text.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    trimmed.starts_with("<svg") || (trimmed.starts_with("<?xml") && trimmed.contains("<svg"))
}

pub fn clipboard_media_type(
    filename: &str,
    media_type: &str,
    bytes: &[u8],
) -> Result<&'static str, String> {
    if looks_like_svg(bytes) {
        return Ok("image/svg+xml");
    }

    match media_type.trim().to_ascii_lowercase().as_str() {
        "image/svg+xml" => return Ok("image/svg+xml"),
        "image/png" => return Ok("image/png"),
        "image/jpg" | "image/jpeg" => return Ok("image/jpeg"),
        "image/gif" => return Ok("image/gif"),
        "image/bmp" => return Ok("image/bmp"),
        "image/webp" => return Ok("image/webp"),
        "image/tiff" | "image/tif" => return Ok("image/tiff"),
        "image/tga" | "image/x-tga" => return Ok("image/x-tga"),
        _ => {}
    }

    match detect_asset_media_type(filename, bytes)? {
        AssetMediaType::Png => Ok("image/png"),
        AssetMediaType::Jpeg => Ok("image/jpeg"),
        AssetMediaType::Bmp => Ok("image/bmp"),
        AssetMediaType::Gif => Ok("image/gif"),
        AssetMediaType::Tiff => Ok("image/tiff"),
        AssetMediaType::Webp => Ok("image/webp"),
        AssetMediaType::Tga => Ok("image/x-tga"),
        AssetMediaType::Svg => Ok("image/svg+xml"),
        other => Err(format!("Unsupported clipboard artwork format: {other:?}")),
    }
}

fn apply_drop_position_after_import(
    ctx: &ServiceContext,
    mut created: Vec<ProjectObject>,
    drop_position: Option<(f64, f64)>,
) -> Result<Vec<ProjectObject>, String> {
    let Some((x, y)) = drop_position else {
        return Ok(created);
    };
    let Some(min_x) = created
        .iter()
        .map(|object| object.bounds.min.x)
        .reduce(f64::min)
    else {
        return Ok(created);
    };
    let Some(min_y) = created
        .iter()
        .map(|object| object.bounds.min.y)
        .reduce(f64::min)
    else {
        return Ok(created);
    };
    let created_ids = created.iter().map(|object| object.id).collect::<Vec<_>>();
    let mut guard = ctx.project.lock().map_err(|e| format!("lock: {e}"))?;
    let project = guard.as_mut().ok_or("No project open")?;
    beambench_core::operations::nudge_objects(project, &created_ids, x - min_x, y - min_y);
    created = created_ids
        .iter()
        .filter_map(|id| project.find_object(*id).cloned())
        .collect();
    Ok(created)
}

#[derive(serde::Deserialize, serde::Serialize)]
pub struct PdfPageRequest {
    file_index: usize,
    pdf_page_count: usize,
    #[serde(skip_deserializing)]
    document_epoch: u64,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfPageSelection {
    pages: Vec<Option<u32>>,
    document_epoch: u64,
}

#[derive(serde::Serialize)]
#[serde(untagged)]
pub enum FileImportOutcome {
    Imported(Vec<ProjectObject>),
    PdfPageRequired(PdfPageRequest),
}

pub fn file_import_outcome(
    result: ServiceResult<Vec<ProjectObject>>,
    document_epoch: u64,
) -> Result<FileImportOutcome, String> {
    match result {
        Ok(objects) => Ok(FileImportOutcome::Imported(objects)),
        Err(error) => match error
            .details
            .and_then(|details| serde_json::from_value::<PdfPageRequest>(details).ok())
        {
            Some(request) => Ok(FileImportOutcome::PdfPageRequired(PdfPageRequest {
                document_epoch,
                ..request
            })),
            None => Err(error.message),
        },
    }
}

pub fn refresh_image_inner(
    svc: &ServiceContext,
    object_id: beambench_core::ObjectId,
) -> Result<ProjectObject, String> {
    let guard = svc.project.lock().map_err(|e| format!("lock: {e}"))?;
    let project = guard.as_ref().ok_or("No project open")?;
    let obj = project
        .find_object(object_id)
        .ok_or("Object not found")?
        .clone();
    let asset_key = match &obj.data {
        ObjectData::RasterImage { asset_key, .. } => asset_key,
        _ => return Err("Object is not a raster image".to_string()),
    };
    let asset_id = AssetId::from_uuid(
        Uuid::parse_str(asset_key).map_err(|e| format!("Invalid asset key: {e}"))?,
    );
    let _asset = project
        .find_asset(asset_id)
        .ok_or("Image asset not found")?;
    let source_path = _asset
        .source_path
        .clone()
        .ok_or("Image source path not available")?;
    drop(guard);
    replace_image_inner(svc, object_id, source_path, false)
}

pub fn replace_image_inner(
    svc: &ServiceContext,
    object_id: beambench_core::ObjectId,
    file_path: String,
    preserve_bounds: bool,
) -> Result<ProjectObject, String> {
    let bytes = std::fs::read(&file_path).map_err(|e| format!("Failed to read image: {e}"))?;
    let decoded = beambench_raster::decode::decode_image_oriented(&bytes)
        .map_err(|e| format!("Failed to decode image: {e}"))?;
    let media_type = detect_asset_media_type(&file_path, &bytes)?;
    let filename = std::path::Path::new(&file_path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("image")
        .to_string();
    let mut guard = svc.project.lock().map_err(|e| format!("lock: {e}"))?;
    let project = guard.as_mut().ok_or("No project open")?;
    let existing = project
        .find_object(object_id)
        .ok_or("Object not found")?
        .clone();
    let existing_bounds = existing.bounds;
    let (old_asset_key, old_asset_id, adjustments) = match &existing.data {
        ObjectData::RasterImage {
            asset_key,
            adjustments,
            ..
        } => (
            asset_key.clone(),
            Uuid::parse_str(asset_key).ok().map(AssetId::from_uuid),
            adjustments.clone(),
        ),
        _ => return Err("Object is not a raster image".to_string()),
    };
    svc.push_project_undo_snapshot(project)
        .map_err(|e| e.to_string())?;
    let asset = Asset::new(
        filename,
        media_type,
        bytes.len() as u64,
        Some(decoded.width()),
        Some(decoded.height()),
    )
    .with_source_path(absolute_source_path(&file_path));
    let asset_id = asset.id;
    project.add_asset(asset, bytes);
    let layer_id = {
        let object = project
            .find_object_mut(object_id)
            .ok_or("Object not found")?;
        object.data = ObjectData::RasterImage {
            asset_key: asset_id.to_string(),
            original_width_px: decoded.width(),
            original_height_px: decoded.height(),
            adjustments,
            masks: Vec::new(),
        };
        object.layer_id
    };
    beambench_service::ops::project::sync_passthrough_layer_objects(project, layer_id);
    if preserve_bounds && let Some(object) = project.find_object_mut(object_id) {
        object.bounds = existing_bounds;
    }
    if let Some(old_asset_id) = old_asset_id
        && !project_references_asset_key(project, &old_asset_key)
    {
        project.remove_asset(old_asset_id);
    }
    let updated = project
        .find_object(object_id)
        .ok_or("Object not found")?
        .clone();
    drop(guard);
    beambench_service::ops::planning::invalidate_plan_cache(svc).map_err(String::from)?;
    Ok(updated)
}

/// Render an image adjustment and dither preview without mutating the project, superseding older request_id calls.
#[allow(clippy::too_many_arguments)]
pub async fn adjust_image_preview(
    svc: Arc<ServiceContext>,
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
    svc.latest_adjust_preview_request_id
        .fetch_max(request_id, std::sync::atomic::Ordering::AcqRel);
    let input = imports::AdjustImagePreviewInput {
        object_id: parse_id(&object_id)?,
        preview_request_id: Some(request_id),
        pixel_sample,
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
    };
    tokio::task::spawn_blocking(move || imports::adjust_image_preview(&svc, input))
        .await
        .map_err(|error| format!("Image adjustment preview task failed: {error}"))?
        .map_err(Into::into)
}

/// Compute recommended brightness, contrast and gamma adjustments for a raster image object without mutating it.
pub fn auto_adjust_image(
    svc: Arc<ServiceContext>,
    object_id: String,
) -> Result<imports::AutoAdjustOutput, String> {
    imports::auto_adjust_image(&svc, parse_id(&object_id)?).map_err(Into::into)
}

/// Supersede in-flight image adjustment preview jobs up to request_id so stale previews abort early.
pub fn cancel_adjust_image_preview(svc: Arc<ServiceContext>, request_id: u64) {
    svc.latest_adjust_preview_request_id
        .fetch_max(request_id, std::sync::atomic::Ordering::AcqRel);
}

/// Supersede in-flight image trace preview jobs up to request_id so stale previews abort early.
pub fn cancel_trace_image_preview(svc: Arc<ServiceContext>, request_id: u64) {
    svc.latest_trace_preview_request_id
        .fetch_max(request_id, std::sync::atomic::Ordering::AcqRel);
}

/// Import base64 SVG or raster clipboard artwork onto layer_id, optionally placed at drop_x and drop_y together.
pub fn import_clipboard_artwork(
    svc: Arc<ServiceContext>,
    data_base64: String,
    filename: String,
    media_type: String,
    layer_id: String,
    drop_x: Option<f64>,
    drop_y: Option<f64>,
) -> Result<Vec<ProjectObject>, String> {
    let drop_position = match (drop_x, drop_y) {
        (Some(x), Some(y)) => Some((x, y)),
        (None, None) => None,
        _ => return Err("dropX and dropY must be provided together".to_string()),
    };
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data_base64.trim())
        .map_err(|e| format!("Failed to decode clipboard artwork: {e}"))?;
    let normalized_media_type = clipboard_media_type(&filename, &media_type, &bytes)?;
    let layer_id = parse_id(&layer_id)?;

    let created = if normalized_media_type == "image/svg+xml" {
        imports::import_art_library_item(
            &svc,
            layer_id,
            "Clipboard SVG",
            &filename,
            normalized_media_type,
            bytes,
        )
        .map_err(String::from)?
    } else {
        vec![
            imports::import_image_from_bytes(&svc, filename, bytes, layer_id)
                .map_err(String::from)?,
        ]
    };

    apply_drop_position_after_import(&svc, created, drop_position)
}

/// Import vector paths from an EPS file at file_path onto layer_id and return the created objects.
pub fn import_eps_file(
    svc: Arc<ServiceContext>,
    file_path: String,
    layer_id: String,
) -> Result<Vec<ProjectObject>, String> {
    imports::import_vector_file_from_path(
        &svc,
        imports::ImportVectorFileInput {
            file_path,
            layer_id: parse_id(&layer_id)?,
            format: imports::VectorImportFormat::Eps,
        },
    )
    .map_err(Into::into)
}

/// Import files delivered by content (HTML5 drag-drop), where the webview
/// cannot expose OS file paths.
pub fn import_file_data(
    svc: Arc<ServiceContext>,
    files: Vec<imports::ImportFileData>,
    layer_id: String,
    create_layer: Option<beambench_service::ops::project::AddObjectLayerInput>,
    pdf_selection: Option<PdfPageSelection>,
    paste_at: Option<(f64, f64)>,
) -> Result<FileImportOutcome, String> {
    let selected_epoch = pdf_selection
        .as_ref()
        .map(|selection| selection.document_epoch);
    let epoch = selected_epoch.unwrap_or_else(|| svc.document_epoch.load(Ordering::Acquire));
    file_import_outcome(
        imports::import_files_from_data_selecting_pdf_pages(
            &svc,
            imports::ImportFilesDataInput {
                create_layer,
                files,
                layer_id: parse_id(&layer_id)?,
            },
            pdf_selection
                .as_ref()
                .map_or(&[], |selection| selection.pages.as_slice()),
            selected_epoch,
            paste_at,
        ),
        epoch,
    )
}

/// Import artwork files from file_paths onto layer_id, returning created objects or a multi-page PDF page prompt.
pub fn import_files(
    svc: Arc<ServiceContext>,
    file_paths: Vec<String>,
    layer_id: String,
    create_layer: Option<beambench_service::ops::project::AddObjectLayerInput>,
    pdf_selection: Option<PdfPageSelection>,
) -> Result<FileImportOutcome, String> {
    let selected_epoch = pdf_selection
        .as_ref()
        .map(|selection| selection.document_epoch);
    let epoch = selected_epoch.unwrap_or_else(|| svc.document_epoch.load(Ordering::Acquire));
    file_import_outcome(
        imports::import_files_from_paths_selecting_pdf_pages(
            &svc,
            imports::ImportFilesInput {
                create_layer,
                file_paths,
                layer_id: parse_id(&layer_id)?,
            },
            pdf_selection
                .as_ref()
                .map_or(&[], |selection| selection.pages.as_slice()),
            selected_epoch,
        ),
        epoch,
    )
}

/// Import vector toolpaths from a G-code file at file_path onto layer_id and return the created objects.
pub fn import_gcode_file(
    svc: Arc<ServiceContext>,
    file_path: String,
    layer_id: String,
) -> Result<Vec<ProjectObject>, String> {
    imports::import_gcode_from_path(
        &svc,
        imports::ImportGcodeInput {
            file_path,
            layer_id: parse_id(&layer_id)?,
        },
    )
    .map_err(Into::into)
}

/// Reload a raster image object from its stored source_path on disk, keeping adjustments and failing if unlinked.
pub fn refresh_image(svc: Arc<ServiceContext>, object_id: String) -> Result<ProjectObject, String> {
    refresh_image_inner(&svc, parse_id(&object_id)?)
}

/// Generate a small dither sample preview image: a horizontal gradient
/// (white→black) processed through the specified raster mode. Returns
/// the result as PNG bytes that the frontend can display directly.
///
/// The gradient is 256×64 pixels at a nominal 254 DPI, so the
/// round-trip is fast (~10ms) and the result clearly shows the
/// visual difference between dither algorithms.
pub fn render_dither_sample(mode: String) -> Result<Vec<u8>, String> {
    use beambench_common::{RasterAdjustments, RasterMode};
    use beambench_raster::{RasterProcessingParams, process_raster};
    use image::{GrayImage, ImageEncoder, Luma, codecs::png::PngEncoder};
    use std::io::Cursor;

    let raster_mode: RasterMode =
        serde_json::from_str(&format!("\"{mode}\"")).map_err(|e| format!("Invalid mode: {e}"))?;

    // Build a 256×64 horizontal gradient: column 0 = white (255),
    // column 255 = black (0). This is the standard test pattern
    // used in the Dither Sample panel.
    let width = 256u32;
    let height = 64u32;
    let mut gradient = GrayImage::new(width, height);
    for y in 0..height {
        for x in 0..width {
            let v = 255 - x as u8;
            gradient.put_pixel(x, y, Luma([v]));
        }
    }

    // PNG-encode the gradient so process_raster can decode it.
    let mut gradient_png: Vec<u8> = Vec::new();
    {
        let encoder = PngEncoder::new(Cursor::new(&mut gradient_png));
        encoder
            .write_image(
                gradient.as_raw(),
                width,
                height,
                image::ExtendedColorType::L8,
            )
            .map_err(|e| format!("Failed to encode gradient: {e}"))?;
    }

    // Run through the raster pipeline with the specified mode.
    let params = RasterProcessingParams {
        source_bytes: gradient_png,
        bounds_mm: (25.4, 6.4), // 256px at 254 DPI ≈ 25.6mm × 6.4mm
        dpi: 254,
        mode: raster_mode,
        adjustments: RasterAdjustments::default(),
        pass_through: false,
        halftone_cells_per_inch: 10,
        halftone_angle_deg: 0.0,
        newsprint_angle_deg: 45.0,
        newsprint_frequency: 10.0,
        invert: false,
    };

    let processed = process_raster(params).map_err(|e| format!("Raster processing failed: {e}"))?;

    // Convert the processed result back to a displayable PNG.
    // Binary format → expand packed bits to 8-bit gray for the PNG.
    let out_width = processed.width_px;
    let out_height = processed.height_px;
    let gray_pixels: Vec<u8> = match processed.format {
        beambench_raster::types::RasterPixelFormat::Binary => {
            let mut pixels = Vec::with_capacity((out_width * out_height) as usize);
            for y in 0..out_height {
                for x in 0..out_width {
                    let byte_idx =
                        (y as usize * (out_width as usize).div_ceil(8)) + (x as usize / 8);
                    let bit_idx = 7 - (x as usize % 8);
                    let is_burn = byte_idx < processed.data.len()
                        && (processed.data[byte_idx] & (1 << bit_idx)) == 0;
                    pixels.push(if is_burn { 0 } else { 255 });
                }
            }
            pixels
        }
        beambench_raster::types::RasterPixelFormat::Grayscale8 => {
            // Grayscale mode: invert so 0=white, 255=black (display convention)
            processed.data.iter().map(|&v| 255 - v).collect()
        }
    };

    let mut out_png: Vec<u8> = Vec::new();
    {
        let encoder = PngEncoder::new(Cursor::new(&mut out_png));
        encoder
            .write_image(
                &gray_pixels,
                out_width,
                out_height,
                image::ExtendedColorType::L8,
            )
            .map_err(|e| format!("Failed to encode output: {e}"))?;
    }

    Ok(out_png)
}

/// Replace a raster image from file_path, keeping adjustments and clearing masks, and return the object.
pub fn replace_image(
    svc: Arc<ServiceContext>,
    object_id: String,
    file_path: String,
) -> Result<ProjectObject, String> {
    replace_image_inner(&svc, parse_id(&object_id)?, file_path, false)
}

/// Replace a raster image object from file_path while preserving its canvas bounds and adjustments, clearing masks.
pub fn replace_image_to_fit(
    svc: Arc<ServiceContext>,
    object_id: String,
    file_path: String,
) -> Result<ProjectObject, String> {
    replace_image_inner(&svc, parse_id(&object_id)?, file_path, true)
}

pub async fn trace_image_colors(
    svc: Arc<ServiceContext>,
    object_id: String,
    boundary: Option<imports::TraceBoundaryPx>,
) -> Result<Vec<ProjectObject>, String> {
    let id = parse_id(&object_id)?;
    tokio::task::spawn_blocking(move || imports::trace_image_colors(&svc, id, boundary))
        .await
        .map_err(|e| format!("Color trace task failed: {e}"))?
        .map_err(|e| e.to_string())
}

/// Trace a raster image object into vector paths, optionally deleting the source, and return the created objects.
#[allow(clippy::too_many_arguments)]
pub async fn trace_image(
    svc: Arc<ServiceContext>,
    object_id: String,
    threshold: u8,
    cutoff: u8,
    turdsize: u32,
    alphamax: f64,
    opttolerance: f64,
    trace_alpha: bool,
    sketch_trace: bool,
    delete_source: bool,
    compound: Option<bool>,
    boundary: Option<imports::TraceBoundaryPx>,
) -> Result<Vec<ProjectObject>, String> {
    let input = imports::TraceImageInput {
        object_id: parse_id(&object_id)?,
        threshold,
        cutoff,
        turdsize,
        alphamax,
        opttolerance,
        trace_alpha,
        sketch_trace,
        delete_source,
        preview_request_id: None,
        boundary,
    };
    let started_at = Instant::now();
    let objects = tokio::task::spawn_blocking(move || {
        imports::trace_raster_image_with_options(&svc, input, compound.unwrap_or(false))
    })
    .await
    .map_err(|e| format!("Trace task failed: {e}"))?
    .map_err(|e| e.to_string())?;
    tracing::info!(target: "perf", operation = "trace_image", duration_ms = started_at.elapsed().as_millis());
    Ok(objects)
}

/// Preview vector tracing for a raster image without mutating the project, superseding older request_id calls.
#[allow(clippy::too_many_arguments)]
pub async fn trace_image_preview(
    svc: Arc<ServiceContext>,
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
    svc.latest_trace_preview_request_id
        .fetch_max(request_id, std::sync::atomic::Ordering::AcqRel);
    let input = imports::TraceImageInput {
        object_id: parse_id(&object_id)?,
        threshold,
        cutoff,
        turdsize,
        alphamax,
        opttolerance,
        trace_alpha,
        sketch_trace,
        delete_source: false,
        preview_request_id: Some(request_id),
        boundary,
    };
    let started_at = Instant::now();
    let output = tokio::task::spawn_blocking(move || imports::trace_image_preview(&svc, input))
        .await
        .map_err(|e| format!("Trace preview task failed: {e}"))?
        .map_err(|e| e.to_string())?;
    tracing::info!(target: "perf", operation = "trace_image_preview", duration_ms = started_at.elapsed().as_millis());
    Ok(output)
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardArtworkPayload {
    data_base64: String,
    filename: String,
    media_type: String,
}

#[derive(Debug, serde::Serialize)]
#[serde(untagged)]
pub enum ClipboardArtwork {
    Payload(ClipboardArtworkPayload),
    Files { paths: Vec<std::path::PathBuf> },
}

/// A file manager may put an icon on the clipboard as well as the original
/// files. Use the file list to distinguish a mixed selection from a preview.
fn copied_artwork_files(
    paths: Vec<std::path::PathBuf>,
    pdf_only: bool,
) -> Result<Option<ClipboardArtwork>, String> {
    let has_pdf = paths.iter().any(|path| {
        path.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
    });
    if pdf_only && !has_pdf {
        return Ok(None);
    }
    if has_pdf && paths.len() > 1 {
        // Send paths to the batch importer so a mixed selection remains one
        // edit without loading every file into the IPC message.
        let paths = paths
            .into_iter()
            .filter(|path| {
                path.extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| {
                        matches!(
                            ext.to_ascii_lowercase().as_str(),
                            "pdf"
                                | "svg"
                                | "png"
                                | "jpeg"
                                | "jpg"
                                | "gif"
                                | "bmp"
                                | "webp"
                                | "tif"
                                | "tiff"
                                | "tga"
                        )
                    })
            })
            .collect();
        return Ok(Some(ClipboardArtwork::Files { paths }));
    }
    let Some(path) = paths.first() else {
        return Ok(None);
    };
    Ok(artwork_payload_from_file(path)?.map(ClipboardArtwork::Payload))
}

fn pdf_payload(bytes: &[u8], filename: String) -> Option<ClipboardArtworkPayload> {
    if bytes.len() > PDF_INPUT_LIMIT || !bytes.starts_with(b"%PDF-") {
        return None;
    }
    Some(ClipboardArtworkPayload {
        data_base64: base64::engine::general_purpose::STANDARD.encode(bytes),
        filename,
        media_type: "application/pdf".into(),
    })
}

const PDF_TOO_LARGE: &str = "PDF exceeds the 64 MiB import limit.";

#[cfg(target_os = "macos")]
fn clipboard_pdf() -> Result<Option<ClipboardArtworkPayload>, String> {
    pasteboard_pdf(&objc2_app_kit::NSPasteboard::generalPasteboard())
}

#[cfg(target_os = "macos")]
fn pasteboard_pdf(
    board: &objc2_app_kit::NSPasteboard,
) -> Result<Option<ClipboardArtworkPayload>, String> {
    // The system pasteboard owns this immutable type identifier.
    let Some(data) = board.dataForType(unsafe { objc2_app_kit::NSPasteboardTypePDF }) else {
        return Ok(None);
    };
    if data.len() > PDF_INPUT_LIMIT {
        return Err(PDF_TOO_LARGE.into());
    }
    Ok(pdf_payload(&data.to_vec(), "Clipboard Artwork.pdf".into()))
}

#[cfg(windows)]
fn clipboard_pdf() -> Result<Option<ClipboardArtworkPayload>, String> {
    use windows_sys::Win32::{
        Foundation::HGLOBAL,
        System::{
            DataExchange::{
                CloseClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW,
            },
            Memory::{GlobalLock, GlobalSize, GlobalUnlock},
        },
    };
    struct OpenBoard;
    impl Drop for OpenBoard {
        fn drop(&mut self) {
            unsafe {
                CloseClipboard();
            }
        }
    }
    struct Locked(HGLOBAL);
    impl Drop for Locked {
        fn drop(&mut self) {
            unsafe {
                GlobalUnlock(self.0);
            }
        }
    }

    // Registered PDF formats contain binary data in a clipboard-owned HGLOBAL.
    // Read only while locked and release the clipboard before the import.
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return Ok(None);
        }
        let _board = OpenBoard;
        for name in [
            "PDF",
            "Portable Document Format",
            "application/pdf",
            "Adobe PDF",
        ] {
            let wide: Vec<_> = name.encode_utf16().chain([0]).collect();
            let format = RegisterClipboardFormatW(wide.as_ptr());
            if format == 0 {
                continue;
            }
            let handle = GetClipboardData(format);
            if handle.is_null() {
                continue;
            }
            let size = GlobalSize(handle);
            if size > PDF_INPUT_LIMIT {
                return Err(PDF_TOO_LARGE.into());
            }
            if size < 5 {
                continue;
            }
            let ptr = GlobalLock(handle).cast::<u8>();
            if ptr.is_null() {
                continue;
            }
            let _locked = Locked(handle);
            let bytes = std::slice::from_raw_parts(ptr, size);
            if bytes.starts_with(b"%PDF-") {
                // GlobalSize may include allocation padding beyond the document.
                let end = bytes
                    .windows(5)
                    .rposition(|s| s == b"%%EOF")
                    .map_or(size, |i| i + 5);
                let pdf = bytes[..end].to_vec();
                drop(_locked);
                drop(_board);
                return Ok(pdf_payload(&pdf, "Clipboard Artwork.pdf".into()));
            }
        }
        Ok(None)
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
fn clipboard_pdf() -> Result<Option<ClipboardArtworkPayload>, String> {
    Ok(None)
}

/// Build a clipboard artwork payload from an on-disk file, when the file is
/// a supported artwork type (PDF, SVG or raster image).
fn artwork_payload_from_file(
    path: &std::path::Path,
) -> Result<Option<ClipboardArtworkPayload>, String> {
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
    {
        use std::io::Read;
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        if !file.metadata().map_err(|e| e.to_string())?.is_file() {
            return Ok(None);
        }
        let mut bytes = Vec::new();
        file.take(PDF_INPUT_LIMIT as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > PDF_INPUT_LIMIT {
            return Err(PDF_TOO_LARGE.into());
        }
        let filename = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        return Ok(pdf_payload(&bytes, filename));
    }
    Ok(image_payload_from_file(path))
}

fn image_payload_from_file(path: &std::path::Path) -> Option<ClipboardArtworkPayload> {
    let filename = path.file_name()?.to_str()?.to_string();
    let bytes = std::fs::read(path).ok()?;
    let media_type = clipboard_media_type(&filename, "", &bytes).ok()?;
    Some(ClipboardArtworkPayload {
        data_base64: base64::engine::general_purpose::STANDARD.encode(&bytes),
        filename,
        media_type: media_type.to_string(),
    })
}

/// Read PDF, SVG, bitmap or copied artwork files. A webview paste may need
/// only the PDF representation hidden by the browser.
pub fn read_clipboard_artwork(pdf_only: bool) -> Result<Option<ClipboardArtwork>, String> {
    if let Ok(mut board) = arboard::Clipboard::new()
        && let Ok(paths) = board.get().file_list()
        && !paths.is_empty()
    {
        return copied_artwork_files(paths, pdf_only);
    }
    if let Some(pdf) = clipboard_pdf()? {
        return Ok(Some(ClipboardArtwork::Payload(pdf)));
    }
    if pdf_only {
        return Ok(None);
    }
    Ok(read_clipboard_image()?.map(ClipboardArtwork::Payload))
}

fn read_clipboard_image() -> Result<Option<ClipboardArtworkPayload>, String> {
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
            && let Some(payload) = artwork_payload_from_file(candidate)?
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

#[cfg(test)]
mod clipboard_tests {
    use super::artwork_payload_from_file;
    use image::{ImageBuffer, Rgba};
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
            .unwrap()
            .expect("png file should produce a payload");
        assert_eq!(payload.filename, "photo.png");
        assert_eq!(payload.media_type, "image/png");
        assert!(!payload.data_base64.is_empty());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn native_pdf_round_trip_on_an_isolated_pasteboard() {
        use base64::Engine;
        use objc2_app_kit::{NSPasteboard, NSPasteboardTypePDF};
        use objc2_foundation::NSData;

        let board = NSPasteboard::pasteboardWithUniqueName();
        board.clearContents();
        assert!(super::pasteboard_pdf(&board).unwrap().is_none());
        let bytes = include_bytes!("../../../beambench-core/tests/fixtures/pdf/two-pages.pdf");
        let data = NSData::with_bytes(bytes);
        assert!(board.setData_forType(Some(&data), unsafe { NSPasteboardTypePDF }));
        let payload = super::pasteboard_pdf(&board).unwrap().unwrap();
        board.clearContents();
        assert_eq!(payload.media_type, "application/pdf");
        assert_eq!(
            base64::engine::general_purpose::STANDARD
                .decode(payload.data_base64)
                .unwrap(),
            bytes
        );
    }

    #[test]
    fn a_mixed_file_selection_keeps_the_real_image_and_pdf_in_order() {
        for names in [["image.png", "art.pdf"], ["art.pdf", "image.png"]] {
            let mut paths: Vec<std::path::PathBuf> =
                names.iter().map(std::path::PathBuf::from).collect();
            paths.push("job.gcode".into());
            let Some(super::ClipboardArtwork::Files { paths }) =
                super::copied_artwork_files(paths, true).unwrap()
            else {
                panic!("expected all copied artwork files");
            };
            assert_eq!(paths, names.map(std::path::PathBuf::from));
        }
    }

    #[test]
    fn copied_pdf_preserves_binary_data_and_rejects_false_extensions() {
        use base64::Engine;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("design.PDF");
        std::fs::write(&path, b"not a PDF").unwrap();
        assert!(artwork_payload_from_file(&path).unwrap().is_none());
        let bytes = b"%PDF-1.7\n%\xff\x00\n%%EOF";
        std::fs::write(&path, bytes).unwrap();
        let payload = artwork_payload_from_file(&path).unwrap().unwrap();
        assert_eq!(payload.media_type, "application/pdf");
        assert_eq!(
            base64::engine::general_purpose::STANDARD
                .decode(payload.data_base64)
                .unwrap(),
            bytes
        );
    }

    #[test]
    fn artwork_payload_rejects_unsupported_files() {
        let dir = tempfile::tempdir().unwrap();
        let txt_path = dir.path().join("notes.txt");
        std::fs::write(&txt_path, b"not artwork").unwrap();

        assert!(
            artwork_payload_from_file(&txt_path).unwrap().is_none(),
            "a copied non-artwork file must paste nothing, never an icon"
        );
    }
}
