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

/// Clear the saved recent-files list and persist settings.
pub fn clear_recent_files(svc: Arc<ServiceContext>) -> Result<(), String> {
    {
        let _settings_edit = svc.lock_settings_edits();
        let mut settings = svc.settings.lock().map_err(|e| format!("lock: {e}"))?;
        settings.clear_recent_files();
    }
    persist::persist_settings_to_disk(&svc);
    Ok(())
}

/// Export the open project or selected objects to an Adobe Illustrator file at path and return the written path.
pub fn export_ai(
    svc: Arc<ServiceContext>,
    path: String,
    selection_only: bool,
    selected_ids: Vec<String>,
) -> Result<String, String> {
    export_design(&svc, path, selection_only, &selected_ids, ExportFormat::Ai)
}

/// Render the open project or selection to a png, jpg or bmp file at pixels_per_mm and return path.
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

/// Export the open project or selected objects to a DXF file at path and return the written path.
pub fn export_dxf(
    svc: Arc<ServiceContext>,
    path: String,
    selection_only: bool,
    selected_ids: Vec<String>,
) -> Result<String, String> {
    export_design(&svc, path, selection_only, &selected_ids, ExportFormat::Dxf)
}

/// Export the open project or selected objects to an EPS file at path and return the written path.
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

/// Export the open project or selected objects to a PDF file at path and return the written path.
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

/// Export the open project or selected objects to an SVG file at path and return the written path.
pub fn export_svg(
    svc: Arc<ServiceContext>,
    path: String,
    selection_only: bool,
    selected_ids: Vec<String>,
) -> Result<String, String> {
    export_design(&svc, path, selection_only, &selected_ids, ExportFormat::Svg)
}

/// Return the list of recently opened or saved project files from settings.
pub fn get_recent_files(svc: Arc<ServiceContext>) -> Result<Vec<RecentFile>, String> {
    let settings = svc.settings.lock().map_err(|e| format!("lock: {e}"))?;
    Ok(settings.get_recent_files().to_vec())
}

/// Render the open project as a printable SVG using black or color mode and operation or outline appearance.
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

/// Save the processed raster bitmap for a project image object to path and return path.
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

// Pass the printer as data, never as a command or a script fragment.
#[cfg(windows)]
fn spooler(script: &str) -> std::process::Command {
    let mut cmd = std::process::Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", script]);
    cmd
}

/// List installed paper printer queues. Use an exact queue name when printing.
pub fn list_printers() -> Result<Vec<String>, String> {
    #[cfg(windows)]
    let result=spooler("[Console]::OutputEncoding=[System.Text.Encoding]::UTF8; Add-Type -AssemblyName System.Drawing; [System.Drawing.Printing.PrinterSettings]::InstalledPrinters").output();
    #[cfg(not(windows))]
    let result = std::process::Command::new("lpstat")
        .args(["-a"])
        .env("LC_ALL", "C")
        .output();
    let output = result.map_err(|e| format!("Paper printing service unavailable: {e}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            #[cfg(windows)]
            let name = line.trim();
            #[cfg(not(windows))]
            let name = line.split_whitespace().next()?;
            (!name.is_empty()).then(|| name.to_owned())
        })
        .collect())
}

/// Submit the current design to a named paper printer, fitted to the printable page. Returns spooler acceptance.
pub fn print_to_printer(
    svc: Arc<ServiceContext>,
    printer: String,
    mode: Option<String>,
    appearance: Option<String>,
    selected_ids: Option<Vec<String>>,
    crop_to_content: Option<bool>,
    copies: Option<u16>,
) -> Result<serde_json::Value, String> {
    use beambench_core::{PrintAppearance, PrintMode};
    use std::{io::Write, process::Stdio};
    let mode = match mode.as_deref().unwrap_or("color") {
        "color" => PrintMode::Color,
        "black" => PrintMode::Black,
        _ => return Err("Choose black or color".into()),
    };
    let appearance = match appearance.as_deref().unwrap_or("operation") {
        "operation" => PrintAppearance::Operation,
        "outline" => PrintAppearance::Outline,
        _ => return Err("Choose operation or outline".into()),
    };
    let copies = copies.unwrap_or(1);
    if copies == 0 || copies > i16::MAX as u16 {
        return Err("Invalid copy count".into());
    }
    if !list_printers()?.contains(&printer) {
        return Err("Choose a queue returned by list_printers".into());
    }
    let ids: Vec<ObjectId> = selected_ids
        .unwrap_or_default()
        .iter()
        .map(|s| parse_id(s))
        .collect::<Result<_, _>>()?;
    let project = beambench_service::ops::planning::current_project(&svc).map_err(String::from)?;
    let png = beambench_core::render_print_png_with_options(
        &project,
        mode,
        appearance,
        !ids.is_empty(),
        &ids,
        crop_to_content.unwrap_or(true),
        300.0 / 25.4,
    )?;
    #[cfg(not(windows))]
    let mut command = std::process::Command::new("lp");
    #[cfg(not(windows))]
    command.args([
        "-d",
        &printer,
        "-n",
        &copies.to_string(),
        "-o",
        "fit-to-page",
        "-t",
        "Beam Bench",
        "-",
    ]);
    #[cfg(windows)]
    let mut command = spooler(
        r#"
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing
$data = New-Object System.IO.MemoryStream
[Console]::OpenStandardInput().CopyTo($data)
$data.Position=0
$image=[Drawing.Image]::FromStream($data)
$doc=New-Object Drawing.Printing.PrintDocument
$doc.PrinterSettings.PrinterName=$env:BB_PRINTER
if (!$doc.PrinterSettings.IsValid) { throw 'Unknown printer' }
$doc.PrinterSettings.Copies=[int16]$env:BB_COPIES
$doc.PrintController=New-Object Drawing.Printing.StandardPrintController
$doc.add_PrintPage({
    param($sender,$e)
    $box=$e.MarginBounds
    $scale=[Math]::Min($box.Width/$image.Width,$box.Height/$image.Height)
    $e.Graphics.DrawImage($image,[int]$box.X,[int]$box.Y,[int]($image.Width*$scale),[int]($image.Height*$scale))
})
$doc.Print()
$doc.Dispose()
$image.Dispose()
"#,
    );
    #[cfg(windows)]
    command
        .env("BB_PRINTER", &printer)
        .env("BB_COPIES", copies.to_string());
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let sent = child
        .stdin
        .take()
        .ok_or("No printer input")?
        .write_all(&png);
    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    sent.map_err(|e| e.to_string())?;
    Ok(
        serde_json::json!({"queued":true,"printer":printer,"copies":copies,"receipt":String::from_utf8_lossy(&output.stdout).trim()}),
    )
}
