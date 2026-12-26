use std::io::Cursor;
use std::path::PathBuf;
use std::sync::Arc;

use beambench_core::ObjectId;
use beambench_core::settings::RecentFile;
use beambench_service::ServiceContext;
use beambench_service::ops::export::{ExportDocumentInput, ExportFormat};
use beambench_service::ops::offline_exporters::{
    OfflineMachineFileExportResult, OfflineMachineFileFormat,
};
use beambench_service::ops::planning::SessionJobOptions;
use beambench_service::persist;

use beambench_service::ops::workflows::project::parse_id;

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrintDocumentResponse {
    title: String,
    svg: String,
}

/// Write a design export atomically through the shared service path.
fn export_design(
    svc: &ServiceContext,
    path: String,
    selection_only: bool,
    selected_ids: &[String],
    format: ExportFormat,
) -> Result<String, String> {
    let selected_ids = selected_ids
        .iter()
        .map(|s| parse_id(s))
        .collect::<Result<Vec<ObjectId>, _>>()?;
    let output = beambench_service::ops::export::export_document(
        svc,
        ExportDocumentInput {
            path: Some(path.clone()),
            selection_only,
            selected_ids,
            format,
        },
    )?;
    Ok(output.path.unwrap_or(path))
}

pub fn clear_recent_files(svc: Arc<ServiceContext>) -> Result<(), String> {
    {
        let _settings_edit = svc.lock_settings_edits();
        let mut settings = svc.settings.lock().map_err(|e| format!("lock: {e}"))?;
        settings.clear_recent_files();
    }
    persist::persist_settings_to_disk(&svc);
    Ok(())
}

pub fn export_ai(
    svc: Arc<ServiceContext>,
    path: String,
    selection_only: bool,
    selected_ids: Vec<String>,
) -> Result<String, String> {
    export_design(&svc, path, selection_only, &selected_ids, ExportFormat::Ai)
}

pub fn export_bitmap_document(
    svc: Arc<ServiceContext>,
    path: String,
    format: String,
    selection_only: bool,
    selected_ids: Vec<String>,
    pixels_per_mm: Option<f64>,
) -> Result<String, String> {
    let parsed_ids: Vec<ObjectId> = selected_ids
        .iter()
        .map(|id| parse_id(id))
        .collect::<Result<Vec<_>, _>>()?;
    let guard = svc.project.lock().map_err(|e| format!("lock: {e}"))?;
    let project = guard.as_ref().ok_or("No project open")?;
    let png = beambench_core::render_print_png_with_options(
        project,
        beambench_core::PrintMode::Color,
        beambench_core::PrintAppearance::Operation,
        selection_only,
        &parsed_ids,
        selection_only,
        pixels_per_mm.unwrap_or(4.0),
    )?;

    let bytes = match format.as_str() {
        "png" => png,
        "jpg" | "bmp" => {
            let image = image::load_from_memory(&png)
                .map_err(|error| format!("Failed to decode rendered bitmap: {error}"))?;
            let image_format = if format == "jpg" {
                image::ImageFormat::Jpeg
            } else {
                image::ImageFormat::Bmp
            };
            let mut output = Cursor::new(Vec::new());
            image
                .write_to(&mut output, image_format)
                .map_err(|error| format!("Failed to encode {format} export: {error}"))?;
            output.into_inner()
        }
        value => return Err(format!("Unsupported bitmap export format: {value}")),
    };

    std::fs::write(&path, bytes).map_err(|error| format!("Failed to write bitmap: {error}"))?;
    Ok(path)
}

pub fn export_dxf(
    svc: Arc<ServiceContext>,
    path: String,
    selection_only: bool,
    selected_ids: Vec<String>,
) -> Result<String, String> {
    export_design(&svc, path, selection_only, &selected_ids, ExportFormat::Dxf)
}

pub fn export_eps(
    svc: Arc<ServiceContext>,
    path: String,
    selection_only: bool,
    selected_ids: Vec<String>,
) -> Result<String, String> {
    export_design(&svc, path, selection_only, &selected_ids, ExportFormat::Eps)
}

/// Export the current execution plan as an offline machine file
/// (Beta: TopWisdom `.out`, Trocen `.ud5`; Experimental: HPGL `.plt`).
///
/// Strictly offline file generation — never registers or connects to a live controller.
pub fn export_offline_machine_file(
    svc: Arc<ServiceContext>,
    format: OfflineMachineFileFormat,
    path: String,
    job_options: Option<SessionJobOptions>,
) -> Result<OfflineMachineFileExportResult, String> {
    let path = PathBuf::from(path);
    beambench_service::ops::offline_exporters::export_offline_machine_file(
        &svc,
        &path,
        format,
        &job_options.unwrap_or_default(),
    )
    .map_err(Into::into)
}

pub fn export_pdf(
    svc: Arc<ServiceContext>,
    path: String,
    selection_only: bool,
    selected_ids: Vec<String>,
) -> Result<String, String> {
    export_design(&svc, path, selection_only, &selected_ids, ExportFormat::Pdf)
}

/// Export the current execution plan as a compiled Ruida `.rd` machine file.
pub fn export_ruida_rd(
    svc: Arc<ServiceContext>,
    path: String,
    job_options: Option<SessionJobOptions>,
) -> Result<beambench_service::ops::machine::RuidaRdExportResult, String> {
    let path = PathBuf::from(path);
    beambench_service::ops::machine::export_ruida_rd(&svc, &path, &job_options.unwrap_or_default())
        .map_err(Into::into)
}

pub fn export_svg(
    svc: Arc<ServiceContext>,
    path: String,
    selection_only: bool,
    selected_ids: Vec<String>,
) -> Result<String, String> {
    export_design(&svc, path, selection_only, &selected_ids, ExportFormat::Svg)
}

pub fn get_recent_files(svc: Arc<ServiceContext>) -> Result<Vec<RecentFile>, String> {
    let settings = svc.settings.lock().map_err(|e| format!("lock: {e}"))?;
    Ok(settings.get_recent_files().to_vec())
}

pub fn render_print_document(
    svc: Arc<ServiceContext>,
    mode: String,
    appearance: Option<String>,
) -> Result<PrintDocumentResponse, String> {
    let mode = match mode.as_str() {
        "black" => beambench_core::PrintMode::Black,
        "color" => beambench_core::PrintMode::Color,
        _ => return Err(format!("Unsupported print mode: {mode}")),
    };
    let appearance = match appearance.as_deref().unwrap_or("operation") {
        "operation" => beambench_core::PrintAppearance::Operation,
        "outline" => beambench_core::PrintAppearance::Outline,
        value => return Err(format!("Unsupported print appearance: {value}")),
    };
    let guard = svc.project.lock().map_err(|e| format!("lock: {e}"))?;
    let project = guard.as_ref().ok_or("No project open")?;
    let document = beambench_core::render_print_document_with_options(
        project,
        mode,
        appearance,
        false,
        &[],
        false,
    )?;
    Ok(PrintDocumentResponse {
        title: document.title,
        svg: document.svg,
    })
}

pub fn save_processed_bitmap(
    svc: Arc<ServiceContext>,
    object_id: String,
    path: String,
) -> Result<String, String> {
    let object_id = parse_id(&object_id)?;
    let path_buf = PathBuf::from(&path);
    let guard = svc.project.lock().map_err(|e| format!("lock: {e}"))?;
    let project = guard.as_ref().ok_or("No project open")?;
    beambench_core::save_processed_bitmap(project, object_id, &path_buf)?;
    Ok(path)
}
