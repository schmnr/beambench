use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use beambench_common::StartFromMode;
use beambench_common::controller_choice::ControllerConnectionEndpoint;
use beambench_common::feedback::{
    ConnectionDiagnosticsSnapshot, DiagnosticBundleV1, DiagnosticClient, DiagnosticConnectionEvent,
    DiagnosticLogEntry, DiagnosticMachine, DiagnosticPanic, DiagnosticPort, DiagnosticProjectLayer,
    DiagnosticProjectMetadata, DiagnosticProjectObject, DiagnosticSessionState, DiagnosticSystem,
    FEEDBACK_HISTORY_MAX_ENTRIES, FEEDBACK_SCHEMA_VERSION, FeedbackHistoryEntry, FeedbackKind,
    FeedbackReportInput, KnownIssueWarning, MAX_FEEDBACK_DESCRIPTION_CHARS,
    MAX_FEEDBACK_REPLY_TO_EMAIL_CHARS, MAX_FEEDBACK_TITLE_CHARS, MAX_PROJECT_ATTACHMENT_RAW_BYTES,
    MAX_SUBMIT_BODY_BYTES, SavedReport, SubmitFeedbackRequest, scrub_and_serialize,
    scrub_deserialized,
};
use beambench_common::geometry::Bounds;
use beambench_common::machine::{PortInfo, SessionState};
use beambench_core::object::ObjectData;
use beambench_core::{MachineProfile, Project};
use beambench_project::save_project_to_bytes;
use beambench_serial::{list_available_ports, recent_serial_traffic};
use chrono::{DateTime, Utc};
use serde_json::json;
use zip::CompressionMethod;
use zip::write::SimpleFileOptions;

use crate::context::{ActiveErrorEntry, ServiceContext};
use crate::error::{ServiceError, ServiceResult};
use crate::persist;

const MAX_PANIC_REPORT_FILE_BYTES: u64 = 256 * 1024;
const MAX_DIAGNOSTIC_PROJECT_ITEMS: usize = 10_000;
const MAX_PANIC_REPORT_BUNDLE_BYTES: usize = 512 * 1024;
const MAX_STARTUP_LOG_BYTES: u64 = 64 * 1024;

pub const KNOWN_ISSUES: &[KnownIssueDefinition] = &[
    KnownIssueDefinition {
        code: "grbl_9600_baud",
        model_contains: "grbl",
        firmware_contains: None,
        configured_baud: Some(9_600),
        severity: "warning",
        message: "GRBL controllers normally use 115200 baud. If this machine is not responding, switch the profile baud rate to 115200 and reconnect.",
    },
    KnownIssueDefinition {
        code: "no_grbl_response",
        model_contains: "grbl",
        firmware_contains: None,
        configured_baud: None,
        severity: "warning",
        message: "No GRBL response has been detected yet. This usually points to the wrong port, wrong baud rate, a missing USB driver, or another app already holding the port.",
    },
];

#[derive(Debug, Clone, Copy)]
pub struct KnownIssueDefinition {
    pub code: &'static str,
    pub model_contains: &'static str,
    pub firmware_contains: Option<&'static str>,
    pub configured_baud: Option<u32>,
    pub severity: &'static str,
    pub message: &'static str,
}

#[derive(Debug, Clone)]
pub struct SubmitTransportRequest {
    pub body: Vec<u8>,
    pub bundle: DiagnosticBundleV1,
}

fn diagnostic_client() -> DiagnosticClient {
    DiagnosticClient {
        app_version: beambench_buildinfo::APP_VERSION.to_owned(),
        tauri_version: None,
        rust_version: Some(beambench_buildinfo::RUSTC_VERSION.to_owned()),
        build_target: beambench_buildinfo::TARGET_TRIPLE.to_owned(),
        git_sha: beambench_buildinfo::GIT_SHA.to_owned(),
    }
}

fn onboarding_bundle(
    ctx: &ServiceContext,
    input: &FeedbackReportInput,
) -> ServiceResult<DiagnosticBundleV1> {
    let created_at = Utc::now().to_rfc3339();
    let first = is_first_use(input);
    let recent_logs = if first {
        vec![]
    } else {
        let guard = ctx
            .onboarding_session
            .lock()
            .map_err(|_| ServiceError::internal("Onboarding session unavailable"))?;
        let session = guard.as_ref().ok_or_else(|| {
            ServiceError::invalid_state("[onboarding_no_baseline] Onboarding session closed.")
        })?;
        super::onboarding::format_log_entries(session, &created_at)
    };
    Ok(DiagnosticBundleV1 {
        schema_version: FEEDBACK_SCHEMA_VERSION,
        kind: input.kind,
        client: diagnostic_client(),
        system: DiagnosticSystem {
            os: std::env::consts::OS.into(),
            arch: std::env::consts::ARCH.into(),
            os_version: super::system_diagnostics::onboarding_os_version(),
            ..Default::default()
        },
        recent_logs,
        created_at,
        machine: Default::default(),
        ports_detected: vec![],
        connection_events: vec![],
        recent_serial: Default::default(),
        recent_panics: vec![],
        terminal_job: None,
        project_metadata: None,
        known_issues: vec![],
        project_file_attached: false,
        source_context: Some(beambench_common::feedback::FeedbackSourceContext {
            source: if first {
                "driver_validation"
            } else {
                "laser_onboarding"
            }
            .into(),
            feature: Some(
                if first {
                    "first_use"
                } else {
                    "machine_onboarding"
                }
                .into(),
            ),
            ..Default::default()
        }),
    })
}

pub fn build_bundle(
    input: &FeedbackReportInput,
    ctx: &ServiceContext,
) -> ServiceResult<DiagnosticBundleV1> {
    validate_feedback_input(input)?;
    // Avoid even collecting unrelated hardware, projects and connection history.
    if is_machine_onboarding_report(input) || is_first_use(input) {
        return onboarding_bundle(ctx, input);
    }

    let project = ctx.project.lock().ok().and_then(|guard| guard.clone());
    let project_metadata = project
        .as_ref()
        .map(|project| build_project_metadata(ctx, project));
    let connection_events = ctx.recent_connection_events();
    let ports_detected = detect_ports(ctx);
    let (machine, test_summary, output_warning) =
        machine_snapshot(ctx, &ports_detected, &connection_events);
    let mut known_issues = known_issues_for(&machine, &connection_events);
    known_issues.extend(output_warning);
    if let (Some(project), Some(x), Some(y)) = (
        &project,
        machine.controller_travel_x_mm,
        machine.controller_travel_y_mm,
    ) {
        let w = project.workspace.bed_width_mm;
        let h = project.workspace.bed_height_mm;
        if x > 0. && y > 0. && ((w - x).abs() > 0.1 || (h - y).abs() > 0.1) {
            known_issues.push(KnownIssueWarning {
                code: "workspace_travel_mismatch".into(), severity: "warning".into(),
                message: format!("Project workspace {w} × {h} mm differs from controller travel {x} × {y} mm. Check placement and travel limits before moving."),
            });
        }
    }
    let locale = ctx
        .settings
        .lock()
        .ok()
        .map(|settings| settings.display_language.clone());

    let mut recent_logs = active_error_entries(ctx);
    if let Ok(entries) = ctx.frame_diagnostics.lock() {
        recent_logs.extend(entries.iter().cloned());
    }
    recent_logs.extend(galvo_profile_entry(ctx));
    if cfg!(target_os = "linux")
        && let Some(dir) = persist::data_dir()
    {
        recent_logs.extend(startup_log_entries(&dir.join("diagnostics")));
    }
    // Read-only: lists attached galvo boards without opening them.
    super::usb_identity_diagnostics::prepend(
        &mut recent_logs,
        super::usb_identity_diagnostics::log_entries(
            &super::usb_identity_diagnostics::cached_listing(),
            &Utc::now().to_rfc3339(),
        ),
    );
    let toast = job_failure_time(input);
    let (terminal_job, recent_serial) = job_evidence(ctx, toast);
    let mut bundle = DiagnosticBundleV1 {
        schema_version: FEEDBACK_SCHEMA_VERSION,
        kind: input.kind,
        created_at: Utc::now().to_rfc3339(),
        client: diagnostic_client(),
        system: super::system_diagnostics::collect(locale),
        machine,
        ports_detected,
        connection_events,
        recent_serial,
        recent_logs,
        recent_panics: recent_panic_reports_for_bundle(ctx),
        terminal_job: terminal_job
            .map(|job| contextualize_terminal_job(job, input.source_context.as_ref())),
        project_metadata,
        known_issues,
        project_file_attached: input.include_project_file,
        source_context: input.source_context.clone(),
    };

    if possible_brltty_conflict(
        &bundle.system,
        &bundle.machine,
        &bundle.ports_detected,
        &bundle.connection_events,
    ) {
        bundle.known_issues.push(KnownIssueWarning {
            code: "linux_brltty_possible_conflict".to_owned(),
            severity: "warning".to_owned(),
            message: "BRLTTY is running and the USB serial port is unavailable. It may be claiming the adapter. Check the kernel log before changing services; BRLTTY may be needed for braille accessibility.".to_owned(),
        });
    }

    // One line in the existing known-issues text; no new report fields.
    if !is_successful_job_compatibility_report(input)
        && let Some(message) = super::job_recovery::continue_job::report_line(ctx)
    {
        bundle.known_issues.push(KnownIssueWarning {
            code: "job_recovery".to_owned(),
            severity: "info".to_owned(),
            message,
        });
    }

    if is_successful_job_compatibility_report(input) {
        minimize_successful_job_compatibility_bundle(&mut bundle);
    }
    if let Some(feature) = machine_catalog_feature(input) {
        minimize_successful_job_compatibility_bundle(&mut bundle);
        // These are owner-written reports, not evidence about the last job.
        bundle.terminal_job = None;
        if feature == "machine_preset_request" {
            // The requested model may be unrelated to the active machine.
            bundle.machine = Default::default();
        } else if feature == "machine_test_report" {
            // Never restore a banner, endpoint, or free-form handshake after minimization.
            bundle.machine.handshake_message = test_summary;
        }
    }
    Ok(bundle)
}

fn is_first_use(input: &FeedbackReportInput) -> bool {
    input
        .source_context
        .as_ref()
        .and_then(|c| c.feature.as_deref())
        == Some("first_use")
}

fn is_machine_onboarding_report(input: &FeedbackReportInput) -> bool {
    input.kind == FeedbackKind::Connectivity
        && input
            .source_context
            .as_ref()
            .and_then(|context| context.feature.as_deref())
            == Some("machine_onboarding")
}

fn machine_catalog_feature(input: &FeedbackReportInput) -> Option<&str> {
    if input.kind != FeedbackKind::Connectivity {
        return None;
    }
    input
        .source_context
        .as_ref()
        .and_then(|context| context.feature.as_deref())
        .filter(|feature| matches!(*feature, "machine_preset_request" | "machine_test_report"))
}

fn is_successful_job_compatibility_report(input: &FeedbackReportInput) -> bool {
    input.kind == FeedbackKind::Connectivity
        && input
            .source_context
            .as_ref()
            .and_then(|context| context.feature.as_deref())
            == Some("job_compatibility_success")
}

fn minimize_successful_job_compatibility_bundle(bundle: &mut DiagnosticBundleV1) {
    // Compatibility reports answer one narrow question: which Beam Bench build,
    // OS/controller family, and machine settings completed a job. Keep personal
    // profile/device identifiers and design/command content out of that report.
    bundle.system.locale = None;
    bundle.system.brltty_running = None;
    bundle.system.brltty_version = None;
    bundle.machine.model = None;
    bundle.machine.profile_id = None;
    bundle.machine.profile_name = None;
    bundle.machine.port_name = None;
    bundle.machine.port_vendor_id = None;
    bundle.machine.port_product_id = None;
    bundle.machine.handshake_message = None;
    bundle.machine.machine_position = None;
    bundle.machine.work_position = None;
    bundle.machine.machine_coordinates_valid = false;
    bundle.ports_detected.clear();
    bundle.connection_events.clear();
    bundle.recent_serial = Default::default();
    bundle.recent_logs.clear();
    bundle.recent_panics.clear();
    bundle.project_metadata = None;
    bundle.known_issues.clear();
    bundle.project_file_attached = false;

    if let Some(job) = bundle.terminal_job.as_mut() {
        job.error = None;
        job.job_console.clear();
        job.session_console.clear();
        if let Some(progress) = job.progress.as_mut() {
            progress.error_message = None;
            progress.buckets.clear();
        }
    }

    if let Some(context) = bundle.source_context.as_mut() {
        context.error_message = None;
        context.stack = None;
        context.correlation_ts = None;
        context.action = None;
        context.error_code = None;
        context.error_details = None;
        context.frame_mode = None;
        context.frame_laser_on = None;
        context.selected_object_count = None;
        context.selected_bounds = None;
        context.jog_request = None;
    }
}

pub fn preview_feedback_report(
    ctx: &ServiceContext,
    input: FeedbackReportInput,
) -> ServiceResult<DiagnosticBundleV1> {
    let bundle = build_bundle(&input, ctx)?;
    scrub_deserialized(&bundle)
        .map_err(|e| ServiceError::internal(format!("Failed to scrub feedback preview: {e}")))
}

pub fn get_connection_diagnostics(
    ctx: &ServiceContext,
) -> ServiceResult<ConnectionDiagnosticsSnapshot> {
    let input = FeedbackReportInput {
        kind: FeedbackKind::Connectivity,
        title: None,
        description: None,
        notes: None,
        reply_to_email: None,
        include_project_file: false,
        source_context: None,
    };
    let bundle = preview_feedback_report(ctx, input)?;
    Ok(ConnectionDiagnosticsSnapshot {
        captured_at: bundle.created_at,
        system: Some(bundle.system),
        ports_detected: bundle.ports_detected,
        machine: bundle.machine,
        connection_events: bundle.connection_events,
        recent_serial: bundle.recent_serial,
        known_issues: bundle.known_issues,
    })
}

pub fn save_feedback_report(
    ctx: &ServiceContext,
    input: FeedbackReportInput,
    path: &Path,
) -> ServiceResult<SavedReport> {
    save_report_with_attachment(ctx, input, path, None)
}

/// Keep approved discovery data separate from the scrubbed feedback report.
/// The same archive can be shared privately if online delivery fails.
pub fn save_report_with_attachment(
    ctx: &ServiceContext,
    input: FeedbackReportInput,
    path: &Path,
    discovery: Option<&str>,
) -> ServiceResult<SavedReport> {
    if let Some(data) = discovery
        && (!is_machine_onboarding_report(&input)
            || input.include_project_file
            || data.len() > 64 * 1024 * 1024
            || !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
            || !serde_json::from_str::<serde_json::Value>(data)
                .is_ok_and(|v| v["schema"] == "beam-bench-transfers-v1"))
    {
        return Err(ServiceError::invalid_input(
            "Expected a laser report archive with discovery data",
        ));
    }
    let bundle = preview_feedback_report(ctx, input.clone())?;
    let project_bytes = if input.include_project_file {
        Some(project_attachment_bytes(ctx)?)
    } else {
        None
    };

    if let Some(bytes) = &project_bytes {
        validate_project_attachment_size(bytes.len())?;
    }

    let request = submit_request(input, bundle, None);
    let report_bytes = scrub_and_serialize(&request)
        .map_err(|e| ServiceError::internal(format!("Failed to serialize feedback report: {e}")))?;

    if let Some(project_bytes) = project_bytes {
        write_report_zip(path, &report_bytes, "project.lzrproj", &project_bytes)?;
    } else if let Some(data) = discovery {
        write_report_zip(path, &report_bytes, "laser-transfers.json", data.as_bytes())?;
    } else {
        write_file_atomic(path, &report_bytes)?;
    }

    let size_bytes = fs::metadata(path)?.len();
    let history = append_feedback_history(FeedbackHistoryEntry {
        recorded_at: Utc::now().to_rfc3339(),
        kind: request.kind,
        title: request.title.clone(),
        report_id: None,
        saved_path: Some(path.to_string_lossy().to_string()),
    });
    if history.is_err() {
        tracing::warn!("Could not record saved report in local history");
    }

    Ok(SavedReport {
        path: path.to_string_lossy().to_string(),
        size_bytes,
    })
}

pub fn build_submit_request_for_transport(
    ctx: &ServiceContext,
    input: FeedbackReportInput,
) -> ServiceResult<SubmitTransportRequest> {
    validate_feedback_submission(&input)?;
    let mut bundle = preview_feedback_report(ctx, input.clone())?;
    let project_blob = if input.include_project_file {
        let project_bytes = project_attachment_bytes(ctx)?;
        validate_project_attachment_size(project_bytes.len())?;
        Some(BASE64_STANDARD.encode(project_bytes))
    } else {
        None
    };
    let mut request = submit_request(input.clone(), bundle.clone(), project_blob.clone());
    let mut bytes = scrub_and_serialize(&request)
        .map_err(|e| ServiceError::internal(format!("Failed to serialize feedback report: {e}")))?;

    if bytes.len() > MAX_SUBMIT_BODY_BYTES && !bundle.recent_panics.is_empty() {
        bundle.recent_panics.clear();
        request = submit_request(input, bundle.clone(), project_blob);
        bytes = scrub_and_serialize(&request).map_err(|e| {
            ServiceError::internal(format!("Failed to serialize feedback report: {e}"))
        })?;
    }

    if bytes.len() > MAX_SUBMIT_BODY_BYTES {
        return Err(ServiceError::invalid_input(format!(
            "Feedback report is too large to submit ({} bytes, limit {MAX_SUBMIT_BODY_BYTES})",
            bytes.len()
        ))
        .with_details(json!({
            "error": "too_large",
            "limit_bytes": MAX_SUBMIT_BODY_BYTES,
            "actual_bytes": bytes.len(),
        })));
    }

    Ok(SubmitTransportRequest {
        body: bytes,
        bundle,
    })
}

pub fn record_feedback_submission(
    input: &FeedbackReportInput,
    report_id: String,
) -> ServiceResult<()> {
    append_feedback_history(FeedbackHistoryEntry {
        recorded_at: Utc::now().to_rfc3339(),
        kind: input.kind,
        title: input.title.clone(),
        report_id: Some(report_id),
        saved_path: None,
    })
}

fn submit_request(
    input: FeedbackReportInput,
    bundle: DiagnosticBundleV1,
    project_file_blob: Option<String>,
) -> SubmitFeedbackRequest {
    let mut input = input;
    if is_machine_onboarding_report(&input) || is_first_use(&input) {
        for field in [&mut input.notes, &mut input.title].into_iter().flatten() {
            *field = super::onboarding::scrub_text(field);
        }
        if let Some(description) = &mut input.description {
            // Redact individual values, so a URL or email cannot eat the JSON delimiters.
            if let Ok(mut value) = serde_json::from_str::<serde_json::Value>(description)
                && (value["schema"] == "laser-evidence-v1" || value["schema"] == "first-use-v1")
            {
                super::onboarding::scrub_fields(&mut value);
                *description = value.to_string();
            } else {
                *description = super::onboarding::scrub_text(description);
            }
        }
    }
    SubmitFeedbackRequest {
        schema_version: FEEDBACK_SCHEMA_VERSION,
        kind: input.kind,
        title: input.title,
        description: input.description,
        notes: input.notes,
        reply_to_email: input.reply_to_email,
        bundle,
        project_file_attached: input.include_project_file,
        project_file_blob,
    }
}

fn validate_feedback_input(input: &FeedbackReportInput) -> ServiceResult<()> {
    if is_first_use(input)
        && (input.include_project_file
            || input.kind != FeedbackKind::Connectivity
            || input.reply_to_email.is_some())
    {
        return Err(ServiceError::invalid_input(
            "First-use reports require a minimal connectivity report.",
        ));
    }
    if machine_catalog_feature(input).is_some() && input.include_project_file {
        return Err(ServiceError::invalid_input(
            "Project files cannot be attached to machine catalog reports",
        ));
    }
    if is_successful_job_compatibility_report(input) && input.include_project_file {
        return Err(ServiceError::invalid_input(
            "Project files cannot be attached to successful job compatibility reports",
        ));
    }
    if is_machine_onboarding_report(input) && input.include_project_file {
        return Err(ServiceError::invalid_input(
            "Project files cannot be attached to laser onboarding reports",
        ));
    }
    if input
        .title
        .as_deref()
        .is_some_and(|title| title.chars().count() > MAX_FEEDBACK_TITLE_CHARS)
    {
        return Err(ServiceError::invalid_input(format!(
            "Title must be {MAX_FEEDBACK_TITLE_CHARS} characters or fewer"
        )));
    }

    let description_chars = input
        .description
        .as_deref()
        .map(str::trim)
        .unwrap_or_default()
        .chars()
        .count();
    if matches!(input.kind, FeedbackKind::Bug | FeedbackKind::Crash) && description_chars == 0 {
        return Err(ServiceError::invalid_input(
            "Description is required for bug and crash reports",
        ));
    }
    if description_chars > MAX_FEEDBACK_DESCRIPTION_CHARS {
        return Err(ServiceError::invalid_input(format!(
            "Description must be {MAX_FEEDBACK_DESCRIPTION_CHARS} characters or fewer"
        )));
    }

    if input
        .notes
        .as_deref()
        .is_some_and(|notes| notes.chars().count() > MAX_FEEDBACK_DESCRIPTION_CHARS)
    {
        return Err(ServiceError::invalid_input(format!(
            "Notes must be {MAX_FEEDBACK_DESCRIPTION_CHARS} characters or fewer"
        )));
    }

    if input
        .reply_to_email
        .as_deref()
        .is_some_and(|email| email.chars().count() > MAX_FEEDBACK_REPLY_TO_EMAIL_CHARS)
    {
        return Err(ServiceError::invalid_input(format!(
            "Reply-to email must be {MAX_FEEDBACK_REPLY_TO_EMAIL_CHARS} characters or fewer"
        )));
    }

    Ok(())
}

fn validate_feedback_submission(input: &FeedbackReportInput) -> ServiceResult<()> {
    validate_feedback_input(input)?;
    if (machine_catalog_feature(input).is_some() || is_machine_onboarding_report(input))
        && input.title.as_deref().unwrap_or_default().trim().is_empty()
    {
        return Err(ServiceError::invalid_input(
            "Manufacturer and exact model are required for machine catalog reports",
        ));
    }
    let note_chars = input
        .notes
        .as_deref()
        .map(str::trim)
        .unwrap_or_default()
        .chars()
        .count();
    if input.kind == FeedbackKind::Connectivity
        && !is_successful_job_compatibility_report(input)
        && note_chars == 0
    {
        return Err(ServiceError::invalid_input(
            if machine_catalog_feature(input).is_some() {
                "Machine details or test results are required for machine catalog reports"
            } else {
                "Machine/controller model and a short description are required for connection reports"
            },
        ));
    }
    Ok(())
}

fn validate_project_attachment_size(size: usize) -> ServiceResult<()> {
    if size > MAX_PROJECT_ATTACHMENT_RAW_BYTES {
        return Err(ServiceError::invalid_input(format!(
            "Project file is too large to attach ({} bytes, limit {MAX_PROJECT_ATTACHMENT_RAW_BYTES})",
            size
        ))
        .with_details(json!({
            "error": "too_large",
            "limit_bytes": MAX_PROJECT_ATTACHMENT_RAW_BYTES,
            "actual_bytes": size,
        })));
    }
    Ok(())
}

fn project_attachment_bytes(ctx: &ServiceContext) -> ServiceResult<Vec<u8>> {
    let project = ctx
        .project
        .lock()
        .map_err(|e| ServiceError::internal(format!("Failed to lock project: {e}")))?
        .clone()
        .ok_or_else(|| ServiceError::not_found("No project is open to attach"))?;
    save_project_to_bytes(&project)
        .map_err(|e| ServiceError::persistence(format!("Failed to serialize project: {e}")))
}

fn bounds_for_objects<'a>(
    objects: impl Iterator<Item = &'a beambench_core::ProjectObject>,
) -> Option<Bounds> {
    objects
        .map(|object| object.bounds)
        .reduce(|bounds, next| bounds.union(&next))
}

fn object_type(object: &ObjectData) -> &'static str {
    match object {
        ObjectData::RasterImage { .. } => "raster_image",
        ObjectData::VectorPath { .. } => "vector_path",
        ObjectData::Shape { .. } => "shape",
        ObjectData::Star { .. } => "star",
        ObjectData::Text { .. } => "text",
        ObjectData::Polygon { .. } => "polygon",
        ObjectData::Barcode { .. } => "barcode",
        ObjectData::Group { .. } => "group",
        ObjectData::VirtualClone { .. } => "virtual_clone",
    }
}

// Notification text can be translated. Match the notification creation time,
// never the time the user opened the dialog or an unrelated help-menu report.
fn job_failure_time(input: &FeedbackReportInput) -> Option<DateTime<Utc>> {
    let source = input.source_context.as_ref()?;
    if input.kind != FeedbackKind::Bug
        || source.source != "error_toast"
        || source.feature.as_deref() != Some("job_failure")
    {
        return None;
    }
    DateTime::parse_from_rfc3339(source.correlation_ts.as_deref()?)
        .ok()
        .map(|time| time.with_timezone(&Utc))
}

fn job_evidence(
    ctx: &ServiceContext,
    toast: Option<DateTime<Utc>>,
) -> (
    Option<beambench_common::feedback::DiagnosticTerminalJob>,
    beambench_common::feedback::DiagnosticSerialTraffic,
) {
    let Ok(last) = ctx.last_terminal_job.lock() else {
        return Default::default();
    };
    let Some(toast) = toast else {
        return (last.clone(), recent_serial_traffic());
    };
    // Keep the diagnostic lock through the trace snapshot. Starting a new job
    // clears the retained diagnostic before transmitting any commands.
    if let Some(job) = last.as_ref()
        && let Ok(captured) = DateTime::parse_from_rfc3339(&job.captured_at)
        && captured.timestamp_millis() <= toast.timestamp_millis()
    {
        return (
            Some(job.clone()),
            beambench_serial::recent_serial_traffic_for_connection_at(toast.into()),
        );
    }
    // Never attach a newer job or its commands to an earlier notification.
    let previous = ctx.previous_failed_job.lock().ok().and_then(|previous| {
        let failure = previous.as_ref()?;
        let captured = DateTime::parse_from_rfc3339(&failure.captured_at)
            .ok()?
            .with_timezone(&Utc);
        let delay = toast.timestamp_millis() - captured.timestamp_millis();
        ((0..=2_000).contains(&delay) && (Utc::now() - captured).num_seconds() <= 300)
            .then(|| failure.clone())
    });
    (previous, Default::default())
}

fn contextualize_terminal_job(
    mut job: beambench_common::feedback::DiagnosticTerminalJob,
    source_context: Option<&beambench_common::feedback::FeedbackSourceContext>,
) -> beambench_common::feedback::DiagnosticTerminalJob {
    let report_time = source_context
        .and_then(|context| context.correlation_ts.as_deref())
        .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
        .map(|value| value.with_timezone(&Utc))
        .unwrap_or_else(Utc::now);
    let captured_at = DateTime::parse_from_rfc3339(&job.captured_at)
        .ok()
        .map(|value| value.with_timezone(&Utc));
    let age_ms = captured_at.map(|captured| {
        report_time
            .signed_duration_since(captured)
            .num_milliseconds()
            .unsigned_abs()
    });
    let relevant = age_ms.is_some_and(|age| age <= 5 * 60 * 1_000);
    job.age_ms = age_ms;
    job.relevant_to_report = Some(relevant);
    // The website's report check refuses a whole report over one field it
    // does not know, and it does not know the depth pass or the resend count
    // yet. Zero is skipped in JSON, so it leaves the field out.
    if let Some(progress) = &mut job.progress {
        progress.depth_pass = None;
        progress.resent_line_batches = 0;
    }
    if !relevant {
        job.job_console.clear();
        job.session_console.clear();
    }
    job
}

fn build_project_metadata(ctx: &ServiceContext, project: &Project) -> DiagnosticProjectMetadata {
    let mut has_raster = false;
    let mut has_vector = false;
    let mut has_text = false;
    for object in &project.objects {
        match &object.data {
            ObjectData::RasterImage { .. } => has_raster = true,
            ObjectData::Text { .. } => has_text = true,
            ObjectData::VectorPath { .. }
            | ObjectData::Shape { .. }
            | ObjectData::Star { .. }
            | ObjectData::Polygon { .. }
            | ObjectData::Barcode { .. }
            | ObjectData::Group { .. }
            | ObjectData::VirtualClone { .. } => has_vector = true,
        }
    }

    let size_bytes = save_project_to_bytes(project)
        .ok()
        .map(|bytes| bytes.len() as u64);

    let output_layer_ids = project
        .layers
        .iter()
        .filter(|layer| layer.enabled && !layer.is_tool_layer)
        .map(|layer| layer.id)
        .collect::<std::collections::HashSet<_>>();
    let artwork_bounds = bounds_for_objects(project.objects.iter());
    let output_bounds = bounds_for_objects(
        project
            .objects
            .iter()
            .filter(|object| object.visible && output_layer_ids.contains(&object.layer_id)),
    );
    let runtime_current_position = ctx
        .optimization_runtime
        .lock()
        .ok()
        .and_then(|runtime| runtime.current_position);
    let placement_target = match project.start_from {
        StartFromMode::AbsoluteCoords => None,
        StartFromMode::CurrentPosition => runtime_current_position,
        StartFromMode::UserOrigin => project.user_origin,
    };
    let cached_plan_bounds = ctx
        .plan_cache
        .lock()
        .ok()
        .and_then(|plan| plan.as_ref().map(|plan| plan.bounds));
    let layers = project
        .layers
        .iter()
        .take(MAX_DIAGNOSTIC_PROJECT_ITEMS)
        .map(|layer| DiagnosticProjectLayer {
            layer_id: layer.id.to_string(),
            enabled: layer.enabled,
            visible: layer.visible,
            is_tool_layer: layer.is_tool_layer,
            operations: layer
                .entries
                .iter()
                .filter_map(|entry| serialized_enum_string(entry.operation))
                .collect(),
        })
        .collect();
    let objects = project
        .objects
        .iter()
        .take(MAX_DIAGNOSTIC_PROJECT_ITEMS)
        .map(|object| DiagnosticProjectObject {
            object_id: object.id.to_string(),
            object_type: object_type(&object.data).to_owned(),
            layer_id: object.layer_id.to_string(),
            visible: object.visible,
            locked: object.locked,
            bounds: object.bounds,
        })
        .collect();

    DiagnosticProjectMetadata {
        object_count: project.objects.len(),
        layer_count: project.layers.len(),
        size_bytes,
        has_raster,
        has_vector,
        has_text,
        workspace_width_mm: project.workspace.bed_width_mm,
        workspace_height_mm: project.workspace.bed_height_mm,
        workspace_origin: serialized_enum_string(project.workspace.origin)
            .unwrap_or_else(|| "unknown".to_owned()),
        start_from: serialized_enum_string(project.start_from)
            .unwrap_or_else(|| "unknown".to_owned()),
        job_origin: serialized_enum_string(project.job_origin)
            .unwrap_or_else(|| "unknown".to_owned()),
        user_origin: project.user_origin,
        runtime_current_position,
        placement_target,
        artwork_bounds,
        output_bounds,
        cached_plan_bounds,
        layers,
        objects,
        project_path: None,
    }
}

fn detect_ports(ctx: &ServiceContext) -> Vec<DiagnosticPort> {
    let owned_port = beambench_owned_serial_port(ctx);

    list_available_ports()
        .unwrap_or_default()
        .into_iter()
        .map(|port| diagnostic_port(port, owned_port.as_deref()))
        .collect()
}

fn serial_port_from_endpoint(endpoint: &ControllerConnectionEndpoint) -> Option<&str> {
    match endpoint {
        ControllerConnectionEndpoint::Serial { port_name, .. } => Some(port_name),
        ControllerConnectionEndpoint::Tcp { .. }
        | ControllerConnectionEndpoint::Udp { .. }
        | ControllerConnectionEndpoint::Usb { .. } => None,
    }
}

fn beambench_owned_serial_port(ctx: &ServiceContext) -> Option<String> {
    let active_port = ctx
        .session
        .lock()
        .ok()
        .and_then(|guard| guard.as_ref().and_then(|session| session.port_name()));
    if active_port.is_some() {
        return active_port;
    }

    ctx.pending_controller_connection
        .lock()
        .ok()
        .and_then(|guard| {
            guard
                .as_ref()
                .and_then(|pending| serial_port_from_endpoint(&pending.endpoint).map(str::to_owned))
        })
}

fn diagnostic_port(port: PortInfo, owned_port: Option<&str>) -> DiagnosticPort {
    DiagnosticPort {
        name: port.port_name.clone(),
        description: non_empty_string(port.description),
        manufacturer: non_empty_string(port.manufacturer),
        vendor_id: port.vid.map(|vid| format!("0x{vid:04x}")),
        product_id: port.pid.map(|pid| format!("0x{pid:04x}")),
        in_use_by_beambench: owned_port.is_some_and(|owned| owned == port.port_name),
        available: owned_port.is_none_or(|owned| owned != port.port_name),
    }
}

fn non_empty_string(value: String) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

/// How the active BSL machine is set up, in one log line. A laser Beam Bench
/// has not been run on is supported from reports like this one, and its
/// owner cannot be expected to describe it. No file, folder, power curve or
/// correction value is in it.
fn galvo_profile_entry(ctx: &ServiceContext) -> Option<DiagnosticLogEntry> {
    let profile = super::machine::active_profile(ctx).ok()?;
    if !profile.firmware_type.eq_ignore_ascii_case("bsl") {
        return None;
    }
    let galvo = profile.galvo.as_ref()?;
    let area = galvo.g3_area_profile.as_deref().map(Path::new);
    let sources: Vec<_> = galvo
        .sources
        .iter()
        .map(|source| {
            serde_json::json!({
                "id": source.id,
                "kind": source.kind,
                "laser_mode": source.g3_laser_mode,
                "frequency_khz": [source.frequency_khz_min, source.frequency_khz_max],
                "power_curve": source.fiber_power_map_percent.is_some()
                    || source.pwm_duty_map_percent.is_some(),
            })
        })
        .collect();
    let message = serde_json::json!({
        "stage": "profile",
        "context": {
            "other_laser": galvo.other_bsl_machine,
            "field_mm": [galvo.field_width_mm, galvo.field_height_mm],
            "sources": sources,
            "source_switch": galvo.g3_source_selector.is_some(),
            "door_input": galvo.cover_input_bit.is_some(),
            "door_check_off": galvo.cover_check_disabled,
            "lift": galvo.g3_z_axis_index.is_some() && galvo.g3_lift_half_mm_pulses.is_some(),
            "standard_values": galvo.uses_standard_bsl_values(),
            "lens_settings": area.is_some(),
            "lens_maps": area.is_some_and(super::bsl_calibration::has_lens_maps),
            "settings_read_by_setup": galvo.g3_import.is_some(),
            "not_found_by_setup": galvo
                .g3_import
                .as_ref()
                .map(|import| import.unresolved.clone())
                .unwrap_or_default(),
        },
    })
    .to_string();
    Some(DiagnosticLogEntry {
        ts: Utc::now().to_rfc3339(),
        level: "INFO".to_owned(),
        target: super::machine::BSL_LOG.to_owned(),
        message,
    })
}

// Model and firmware strings come from the controller. Report only short
// version numbers and module codes, never the device name or a raw reply.
fn aliencell_version(value: &str) -> Option<String> {
    static VERSION: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)^(?:grbl(?:hal)?\s+|(?:E1|X1(?:[-_ ]?L(?:ITE)?)?)[-_ ])?v?([0-9]{1,3}\.[0-9]{1,3}[a-z]?(?:\.[0-9]{1,8})?)(?:$|[ :_-])").unwrap()
    });
    VERSION
        .captures(value.trim())
        .map(|caps| caps[1].to_owned())
}

fn aliencell_module(value: &str) -> String {
    static MODULE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"(?i)^(?:X1(?:[-_ ]?L(?:ITE)?)?|E1)[-_](?:PW|IR|UV|D|L)?[0-9]{1,3}W?(?:[-_][0-9]{1,2})?$",
        )
        .unwrap()
    });
    let value = value.trim();
    if MODULE.is_match(value) {
        value.to_ascii_uppercase()
    } else if value.is_empty() {
        "missing".into()
    } else {
        "unrecognized".into()
    }
}

fn aliencell_usb_settings(settings: &std::collections::HashMap<String, String>) -> String {
    let number = |key: &str| {
        settings
            .get(key)
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v >= 0. && *v <= 1_000_000.)
            .map(|v| v.to_string())
            .unwrap_or_else(|| "unknown".into())
    };
    format!(
        "GRBL USB. Module not reported. Controller settings $30={} $32={}.",
        number("$30"),
        number("$32")
    )
}

#[cfg(test)]
fn build_machine_diagnostics(
    ctx: &ServiceContext,
    ports: &[DiagnosticPort],
    connection_events: &[DiagnosticConnectionEvent],
) -> DiagnosticMachine {
    machine_snapshot(ctx, ports, connection_events).0
}

// Build both views under the same session lock. The optional summary is
// suitable for an owner test report even when full diagnostics are omitted.
fn machine_snapshot(
    ctx: &ServiceContext,
    ports: &[DiagnosticPort],
    connection_events: &[DiagnosticConnectionEvent],
) -> (DiagnosticMachine, Option<String>, Option<KnownIssueWarning>) {
    use crate::runtime::MachineSessionHandle;
    let profile = ctx.settings.lock().ok().and_then(|settings| {
        settings.active_profile_id.and_then(|id| {
            settings
                .machine_profiles
                .iter()
                .find(|p| p.id == id)
                .cloned()
        })
    });
    let profile_baud_rate = profile.as_ref().map(|profile| profile.default_baud_rate);
    let profile_fields = MachineProfileDiagnosticFields::from_profile(profile.as_ref());

    let session = ctx.session.lock().ok();
    let Some(session) = session.as_deref().and_then(|guard| guard.as_ref()) else {
        drop(session);
        let pending_endpoint = ctx
            .pending_controller_connection
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().map(|pending| pending.endpoint.clone()));
        let last_port_event = connection_events
            .iter()
            .rev()
            .find(|event| event.port_name.is_some());
        let port_name = pending_endpoint
            .as_ref()
            .map(ControllerConnectionEndpoint::display_name)
            .or_else(|| last_port_event.and_then(|event| event.port_name.clone()));
        let attempt_events = current_connection_attempt(connection_events);
        let transport_kind = pending_endpoint
            .as_ref()
            .and_then(|endpoint| serialized_enum_string(endpoint.transport_kind()))
            .or_else(|| {
                attempt_events
                    .iter()
                    .rev()
                    .find_map(|event| event.transport_kind.clone())
            });
        let serial_transport = transport_kind
            .as_deref()
            .is_none_or(|kind| kind == "serial");
        let successful_connection = attempt_events
            .iter()
            .rev()
            .find(|event| matches!(event.stage.as_str(), "ready" | "connected"));
        let port = port_name
            .as_deref()
            .and_then(|attempted| ports.iter().find(|port| port.name == attempted));
        let failure = latest_connection_failure(connection_events);
        let waiting_for_choice = pending_endpoint.is_some();
        let machine = DiagnosticMachine {
            connected: false,
            // A profile label is not a controller model. This remains unknown
            // until a live protocol identity has been established.
            model: None,
            profile_id: profile_fields.profile_id,
            profile_name: profile_fields.profile_name,
            profile_preset_id: profile_fields.profile_preset_id,
            profile_preset_version: profile_fields.profile_preset_version,
            firmware_type: profile_fields.firmware_type,
            controller_family: None,
            controller_model: None,
            transport_kind,
            transfer_mode: profile_fields.transfer_mode,
            s_value_max: profile_fields.s_value_max,
            homing_enabled: profile_fields.homing_enabled,
            use_constant_power: profile_fields.use_constant_power,
            emit_s_every_g1: profile_fields.emit_s_every_g1,
            use_g0_for_overscan: profile_fields.use_g0_for_overscan,
            bed_width_mm: profile_fields.bed_width_mm,
            bed_height_mm: profile_fields.bed_height_mm,
            workspace_origin: profile_fields.workspace_origin,
            max_speed_mm_min: profile_fields.max_speed_mm_min,
            controller_travel_x_mm: None,
            controller_homing_enabled: None,
            controller_homing_direction: None,
            controller_travel_y_mm: None,
            run_state: None,
            machine_position: None,
            work_position: None,
            machine_coordinates_valid: false,
            firmware_version: None,
            baud_rate: serial_transport
                .then(|| {
                    pending_endpoint
                        .as_ref()
                        .and_then(ControllerConnectionEndpoint::baud_rate)
                        .or_else(|| last_port_event.and_then(|event| event.baud_rate))
                        .or(profile_baud_rate)
                })
                .flatten(),
            port_name,
            port_vendor_id: port.and_then(|port| port.vendor_id.clone()).or_else(|| {
                attempt_events
                    .iter()
                    .rev()
                    .find_map(|event| event.vendor_id.clone())
            }),
            port_product_id: port.and_then(|port| port.product_id.clone()).or_else(|| {
                attempt_events
                    .iter()
                    .rev()
                    .find_map(|event| event.product_id.clone())
            }),
            session_state: if waiting_for_choice {
                DiagnosticSessionState::Connecting
            } else if failure.is_some_and(|event| event.stage == "open_failed") {
                // The transport never opened. Keep the precise stage in the
                // event log and use the existing wire state for older servers.
                DiagnosticSessionState::Error
            } else if failure.is_some() {
                DiagnosticSessionState::HandshakeFailed
            } else {
                DiagnosticSessionState::Disconnected
            },
            handshake_message: if waiting_for_choice {
                Some("Controller detected; waiting for controller selection".to_owned())
            } else {
                failure
                    .map(connection_failure_summary)
                    .or_else(|| {
                        successful_connection.map(|event| {
                            format!(
                                "Disconnected. Last connection succeeded. {}",
                                event.message.as_deref().unwrap_or_default()
                            )
                            .trim()
                            .to_owned()
                        })
                    })
                    .or_else(|| Some("Disconnected".to_owned()))
            },
        };
        return (machine, None, None);
    };

    let controller_info = session.controller_info().unwrap_or_default();
    let mut firmware_version = controller_info
        .get("VER")
        .or_else(|| controller_info.get("Banner"))
        .cloned();
    let port_name = session.port_name();
    let port = port_name
        .as_deref()
        .and_then(|active| ports.iter().find(|port| port.name == active));
    let active_port_baud_rate = connection_events
        .iter()
        .rev()
        .find(|event| {
            event.baud_rate.is_some() && (port_name.is_none() || event.port_name == port_name)
        })
        .and_then(|event| event.baud_rate);
    let session_state = session.session_state();
    let state = session_state_to_diagnostic(session_state);
    let status = session.machine_status();
    let aliencell_usb = matches!(session, MachineSessionHandle::Grbl(_))
        && session.transport_kind() == beambench_common::machine::TransportKind::Serial
        && profile_fields
            .profile_preset_id
            .as_deref()
            .is_some_and(super::profiles::aliencell_usb_id);
    let aliencell = aliencell_usb || matches!(session, MachineSessionHandle::AliencellWifi(_));
    let connected = if aliencell {
        matches!(
            session_state,
            SessionState::Ready
                | SessionState::Running
                | SessionState::Paused
                | SessionState::Alarm
        )
    } else {
        session_state != SessionState::Disconnected
    };
    let controller_settings = if aliencell && !connected {
        firmware_version = None;
        Default::default()
    } else {
        session.controller_settings().unwrap_or_default()
    };
    let controller_travel_x_mm = controller_settings
        .get("$130")
        .and_then(|value| value.parse::<f64>().ok());
    let controller_travel_y_mm = controller_settings
        .get("$131")
        .and_then(|value| value.parse::<f64>().ok());

    let summary = match session {
        MachineSessionHandle::AliencellWifi(wifi) if connected => {
            firmware_version = controller_info
                .get("firmware_version")
                .and_then(|v| aliencell_version(v));
            Some(format!(
                "Wi-Fi GetAllInfo. Module {}. State {}. Last frame {}.",
                aliencell_module(wifi.laser_model()),
                wifi.raw_state(),
                wifi.frame_observation(profile.as_ref().map(|p| p.id))
            ))
        }
        MachineSessionHandle::Grbl(_) if connected && aliencell_usb => {
            firmware_version = firmware_version.as_deref().and_then(aliencell_version);
            Some(aliencell_usb_settings(&controller_settings))
        }
        _ => None,
    }
    .map(|details| {
        let caps = session.capabilities();
        format!(
            "{details} Driver controls frame={}, jog={}, pause/resume={}, home={}.",
            caps.can_frame, caps.can_jog, caps.can_pause_resume, caps.can_home
        )
    });

    let machine = DiagnosticMachine {
        connected,
        model: serialized_enum_string(session.controller_model()),
        profile_id: profile_fields.profile_id,
        profile_name: profile_fields.profile_name,
        profile_preset_id: profile_fields.profile_preset_id,
        profile_preset_version: profile_fields.profile_preset_version,
        firmware_type: profile_fields.firmware_type,
        controller_family: serialized_enum_string(session.controller_family()),
        controller_model: serialized_enum_string(session.controller_model()),
        transport_kind: serialized_enum_string(session.transport_kind()),
        transfer_mode: profile_fields.transfer_mode,
        s_value_max: profile_fields.s_value_max,
        homing_enabled: profile_fields.homing_enabled,
        use_constant_power: profile_fields.use_constant_power,
        emit_s_every_g1: profile_fields.emit_s_every_g1,
        use_g0_for_overscan: profile_fields.use_g0_for_overscan,
        bed_width_mm: profile_fields.bed_width_mm,
        bed_height_mm: profile_fields.bed_height_mm,
        workspace_origin: profile_fields.workspace_origin,
        max_speed_mm_min: profile_fields.max_speed_mm_min,
        controller_travel_x_mm,
        controller_homing_enabled: controller_settings
            .get("$22")
            .and_then(|value| value.parse::<f64>().ok())
            .filter(|value| value.is_finite())
            .map(|value| value != 0.0),
        controller_homing_direction: controller_settings
            .get("$23")
            .and_then(|value| value.parse::<u8>().ok()),
        controller_travel_y_mm,
        run_state: Some(status.run_state),
        machine_position: Some(status.machine_position),
        work_position: Some(status.work_position),
        machine_coordinates_valid: ctx
            .machine_coordinates_valid
            .load(std::sync::atomic::Ordering::Acquire),
        firmware_version,
        baud_rate: (session.transport_kind() == beambench_common::machine::TransportKind::Serial)
            .then(|| active_port_baud_rate.or(profile_baud_rate))
            .flatten(),
        port_name,
        port_vendor_id: port.and_then(|port| port.vendor_id.clone()),
        port_product_id: port.and_then(|port| port.product_id.clone()),
        session_state: state,
        handshake_message: summary
            .clone()
            .or_else(|| handshake_message(session.session_state(), &controller_info)),
    };
    let output_warning = match session {
        MachineSessionHandle::Grbl(grbl)
            if grbl.needs_output_confirmation()
                || super::machine::reports_live_output(grbl.last_status()) =>
        {
            Some(KnownIssueWarning {
                code: if super::machine::can_request_output_off(grbl)
                    && !ctx.macro_running.load(std::sync::atomic::Ordering::Acquire)
                    && ctx.job.try_lock().is_ok_and(|job| job.is_none())
                    && ctx
                        .active_laser_fire
                        .try_lock()
                        .is_ok_and(|fire| fire.is_none())
                {
                    "controller_output_unconfirmed"
                } else {
                    "controller_output_not_verified"
                }
                .into(),
                severity: "warning".into(),
                message: format!(
                    "Output off unconfirmed. GRBL output {}, speed {}. Check the controller before moving.",
                    match status.spindle_enabled {
                        Some(true) => "enabled",
                        Some(false) => "disabled",
                        None => "unknown",
                    },
                    if status.invalid_spindle_speed {
                        "invalid".to_owned()
                    } else {
                        grbl.reported_spindle_speed()
                            .map_or_else(|| "not reported".into(), |v| v.to_string())
                    }
                ),
            })
        }
        _ => None,
    };
    (machine, summary, output_warning)
}

#[derive(Default)]
struct MachineProfileDiagnosticFields {
    profile_id: Option<String>,
    profile_name: Option<String>,
    profile_preset_id: Option<String>,
    profile_preset_version: Option<u32>,
    firmware_type: Option<String>,
    transfer_mode: Option<String>,
    s_value_max: Option<u32>,
    homing_enabled: Option<bool>,
    use_constant_power: Option<bool>,
    emit_s_every_g1: Option<bool>,
    use_g0_for_overscan: Option<bool>,
    bed_width_mm: Option<f64>,
    bed_height_mm: Option<f64>,
    workspace_origin: Option<String>,
    max_speed_mm_min: Option<f64>,
}

impl MachineProfileDiagnosticFields {
    fn from_profile(profile: Option<&MachineProfile>) -> Self {
        let Some(profile) = profile else {
            return Self::default();
        };
        Self {
            profile_id: Some(profile.id.to_string()),
            profile_name: Some(profile.name.clone()),
            profile_preset_id: profile.preset_id.clone(),
            profile_preset_version: profile.preset_version,
            firmware_type: Some(profile.firmware_type.clone()),
            transfer_mode: serialized_enum_string(profile.transfer_mode),
            s_value_max: Some(profile.s_value_max),
            homing_enabled: Some(profile.homing_enabled),
            use_constant_power: Some(profile.use_constant_power),
            emit_s_every_g1: Some(profile.emit_s_every_g1),
            use_g0_for_overscan: Some(profile.use_g0_for_overscan),
            bed_width_mm: Some(profile.bed_width_mm),
            bed_height_mm: Some(profile.bed_height_mm),
            workspace_origin: serialized_enum_string(profile.origin),
            max_speed_mm_min: Some(profile.max_speed_mm_min),
        }
    }
}

fn serialized_enum_string<T: serde::Serialize>(value: T) -> Option<String> {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
}

fn session_state_to_diagnostic(state: SessionState) -> DiagnosticSessionState {
    match state {
        SessionState::Disconnected => DiagnosticSessionState::Disconnected,
        SessionState::Connecting | SessionState::TransportOpen | SessionState::WaitingForBanner => {
            DiagnosticSessionState::Connecting
        }
        SessionState::Ready | SessionState::Validating | SessionState::Alarm => {
            DiagnosticSessionState::Connected
        }
        SessionState::Running | SessionState::Paused => DiagnosticSessionState::Streaming,
        SessionState::Error => DiagnosticSessionState::Error,
    }
}

fn handshake_message(
    state: SessionState,
    controller_info: &std::collections::HashMap<String, String>,
) -> Option<String> {
    if let Some(banner) = controller_info.get("Banner") {
        return Some(format!("Detected GRBL response: {banner}"));
    }

    match state {
        SessionState::WaitingForBanner | SessionState::TransportOpen | SessionState::Connecting => {
            Some("No GRBL response yet - possible baud rate or driver issue".to_owned())
        }
        SessionState::Error => Some("Connection error".to_owned()),
        _ => None,
    }
}

fn latest_connection_failure(
    events: &[DiagnosticConnectionEvent],
) -> Option<&DiagnosticConnectionEvent> {
    for event in events.iter().rev() {
        // Optional motion after a successful handshake is not a transport failure.
        if event.stage.starts_with("home_on_connect_") {
            continue;
        }
        let failed_stage = event.stage.ends_with("_failed")
            || event.stage.ends_with("_timeout")
            || event.stage == "banner_timeout";
        if event.error.is_some() || failed_stage {
            return Some(event);
        }
        if matches!(
            event.stage.as_str(),
            "open_attempt" | "transport_open" | "connection_attempt" | "ready" | "connected"
        ) {
            return None;
        }
    }
    None
}

fn current_connection_attempt(
    events: &[DiagnosticConnectionEvent],
) -> &[DiagnosticConnectionEvent] {
    let start = events
        .iter()
        .rposition(|event| {
            matches!(
                event.stage.as_str(),
                "open_attempt" | "transport_open" | "connection_attempt" | "open_failed"
            )
        })
        .unwrap_or(0);
    &events[start..]
}

fn connection_failure_summary(event: &DiagnosticConnectionEvent) -> String {
    if event.error_code.as_deref() == Some("lihuiyu_incompatible_windows_driver") {
        let driver = event
            .usb_driver
            .as_deref()
            .unwrap_or("an incompatible driver");
        return format!(
            "This Lihuiyu controller is using Windows USB driver {driver}. Beam Bench requires WinUSB for USB device 1a86:5512. Reconnect the controller and refresh the USB list after changing the driver."
        );
    }
    if event.error_code.as_deref() == Some("serial_port_unavailable")
        || event
            .error
            .as_deref()
            .is_some_and(|error| error.contains("[serial_port_unavailable]"))
    {
        return match event.port_name.as_deref() {
            Some(port) => format!(
                "Beam Bench could not open {port}. Another application may be using the port, or the controller may have been disconnected."
            ),
            None => "Beam Bench could not open the serial port. Another application may be using it, or the controller may have been disconnected.".to_owned(),
        };
    }
    if (event.error_code.as_deref() == Some("serial_status_write_failed")
        || (event.stage == "manual_connect_failed"
            && matches!(
                event.error_code.as_deref(),
                Some("serial_open_no_response" | "serial_data_no_status")
            )))
        && let Some(message) = &event.message
    {
        return message.clone();
    }
    if event.error_code.as_deref() == Some("serial_open_no_response") {
        return match event.port_name.as_deref() {
            Some(port) => format!(
                "Beam Bench opened {port}, but no supported controller replied. The USB driver and port access worked; confirm the controller model, power, and selected port."
            ),
            None => "Beam Bench opened the serial port, but no supported controller replied. Confirm the controller model, power, and selected port.".to_owned(),
        };
    }
    if event.error_code.as_deref() == Some("serial_protocol_unrecognized") {
        return match event.port_name.as_deref() {
            Some(port) => format!(
                "Beam Bench received data from {port}, but it did not match a supported controller protocol. Confirm the controller-board model and its documented serial settings."
            ),
            None => "Beam Bench received serial data, but it did not match a supported controller protocol. Confirm the controller-board model and its documented serial settings.".to_owned(),
        };
    }

    event
        .error
        .clone()
        .or_else(|| event.message.clone())
        .unwrap_or_else(|| "Connection failed".to_owned())
}

fn active_error_entries(ctx: &ServiceContext) -> Vec<DiagnosticLogEntry> {
    ctx.active_errors
        .lock()
        .map(|errors| {
            errors
                .iter()
                .rev()
                .take(200)
                .map(log_entry_from_active_error)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect()
        })
        .unwrap_or_default()
}

fn log_entry_from_active_error(entry: &ActiveErrorEntry) -> DiagnosticLogEntry {
    // Active errors include plain service messages as well as tracing lines.
    let (level, target, message) = entry
        .line
        .split_once(' ')
        .filter(|(level, _)| matches!(*level, "ERROR" | "WARN" | "INFO" | "DEBUG" | "TRACE"))
        .and_then(|(level, rest)| {
            rest.split_once(": ")
                .map(|(target, message)| (level, target, message))
        })
        .unwrap_or(("ERROR", "beambench", entry.line.as_str()));
    DiagnosticLogEntry {
        ts: entry.ts.to_rfc3339(),
        level: level.to_owned(),
        target: target.to_owned(),
        message: message.to_owned(),
    }
}

fn startup_log_entries(dir: &Path) -> Vec<DiagnosticLogEntry> {
    ["startup.previous.log", "startup.log"]
        .into_iter()
        .filter_map(|name| {
            let mut file = fs::File::open(dir.join(name)).ok()?;
            let metadata = file.metadata().ok()?;
            if !metadata.is_file() || metadata.len() == 0 {
                return None;
            }
            let mut bytes = Vec::new();
            let mut message = String::new();
            if metadata.len() > MAX_STARTUP_LOG_BYTES {
                Read::by_ref(&mut file)
                    .take(4096)
                    .read_to_end(&mut bytes)
                    .ok()?;
                message.push_str(&String::from_utf8_lossy(&bytes));
                message.push_str("\n--- middle of startup log omitted ---\n");
                bytes.clear();
                file.seek(SeekFrom::End(-((MAX_STARTUP_LOG_BYTES - 4096) as i64)))
                    .ok()?;
            }
            file.take(MAX_STARTUP_LOG_BYTES - message.len().min(4096) as u64)
                .read_to_end(&mut bytes)
                .ok()?;
            message.push_str(&String::from_utf8_lossy(&bytes));
            Some(DiagnosticLogEntry {
                ts: DateTime::<Utc>::from(metadata.modified().ok()?).to_rfc3339(),
                level: "info".to_owned(),
                target: format!("native_startup::{name}"),
                message,
            })
        })
        .collect()
}

fn recent_panic_reports_for_bundle(ctx: &ServiceContext) -> Vec<DiagnosticPanic> {
    let mut total_bytes = 2usize;
    let mut reports = Vec::new();

    for stored in ctx.recent_panic_reports() {
        let Ok(report_bytes) = serde_json::to_vec(&stored.report) else {
            continue;
        };
        let separator_bytes = usize::from(!reports.is_empty());
        let next_total = total_bytes + separator_bytes + report_bytes.len();
        if next_total > MAX_PANIC_REPORT_BUNDLE_BYTES {
            break;
        }
        total_bytes = next_total;
        reports.push(stored.report);
    }

    reports
}

fn possible_brltty_conflict(
    system: &DiagnosticSystem,
    machine: &DiagnosticMachine,
    ports: &[DiagnosticPort],
    events: &[DiagnosticConnectionEvent],
) -> bool {
    if system.os != "linux"
        || system.brltty_running != Some(true)
        || machine.connected
        || matches!(machine.session_state, DiagnosticSessionState::Connecting)
        || machine
            .transport_kind
            .as_deref()
            .is_some_and(|kind| kind != "serial")
    {
        return false;
    }
    let Some(port) = machine.port_name.as_deref().filter(|port| {
        port.starts_with("/dev/ttyUSB")
            || port.starts_with("/dev/ttyACM")
            || port.starts_with("/dev/serial/")
    }) else {
        return false;
    };
    let failure = latest_connection_failure(events);
    // Permission errors need their own remedy, even if the port has since vanished.
    if failure
        .and_then(|event| event.error.as_deref())
        .is_some_and(|error| {
            let error = error.to_ascii_lowercase();
            error.contains("permission denied")
                || error.contains("access denied")
                || error.contains("dialout")
        })
    {
        return false;
    }
    // Enumeration uses tty names; an existing by-id/by-path alias is not missing.
    let missing = !ports.iter().any(|detected| detected.name == port)
        && (!port.starts_with("/dev/serial/")
            || matches!(std::path::Path::new(port).try_exists(), Ok(false)));
    // A device-ownership conflict reads as the port being busy while it is
    // still enumerated: something else already holds it open.
    let ownership_conflict = failure
        .and_then(|event| event.error.as_deref())
        .is_some_and(|error| {
            let error = error.to_ascii_lowercase();
            error.contains("busy") || error.contains("resource temporarily unavailable")
        });
    // A vanished port on its own is not evidence: switching the laser off, or
    // ending a job, removes the port the same way. Ubuntu and Mint ship brltty
    // running by default, so that alone would accuse every normal disconnect.
    // Require the session to have actually failed against the missing port.
    (missing && failure.is_some()) || ownership_conflict
}

fn known_issues_for(
    machine: &DiagnosticMachine,
    connection_events: &[DiagnosticConnectionEvent],
) -> Vec<KnownIssueWarning> {
    let attempt_events = current_connection_attempt(connection_events);
    let response_detected = machine
        .firmware_version
        .as_deref()
        .is_some_and(|version| !version.trim().is_empty())
        || matches!(
            machine.session_state,
            DiagnosticSessionState::Connected | DiagnosticSessionState::Streaming
        )
        || attempt_events.iter().any(|event| {
            matches!(
                event.stage.as_str(),
                "ready" | "connected" | "banner_received"
            )
        });
    let connection_attempted = matches!(
        machine.session_state,
        DiagnosticSessionState::Connecting | DiagnosticSessionState::HandshakeFailed
    ) || attempt_events.iter().any(|event| {
        matches!(
            event.stage.as_str(),
            "open_attempt" | "transport_open" | "connection_attempt" | "open_failed"
        )
    });
    let serial_transport = machine
        .transport_kind
        .as_deref()
        .is_none_or(|kind| kind == "serial");
    let issue_match_text = [
        machine.model.as_deref(),
        machine.firmware_type.as_deref(),
        machine.controller_family.as_deref(),
        machine.controller_model.as_deref(),
        machine.firmware_version.as_deref(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" ")
    .to_lowercase();
    let firmware = machine
        .firmware_version
        .as_deref()
        .unwrap_or_default()
        .to_lowercase();

    let mut issues = KNOWN_ISSUES
        .iter()
        .filter(|issue| issue_match_text.contains(issue.model_contains))
        .filter(|issue| {
            issue
                .firmware_contains
                .is_none_or(|needle| firmware.contains(needle))
        })
        .filter(|issue| {
            issue
                .configured_baud
                .is_none_or(|baud| machine.baud_rate == Some(baud))
        })
        .filter(|issue| issue.code != "no_grbl_response" || (connection_attempted && !response_detected))
        .filter(|issue| issue.code != "grbl_9600_baud" || serial_transport)
        .map(|issue| KnownIssueWarning {
            code: issue.code.to_owned(),
            severity: issue.severity.to_owned(),
            message: if issue.code == "no_grbl_response" && matches!(machine.transport_kind.as_deref(), Some("tcp" | "udp")) {
                "No GRBL response has been detected on this network connection. Check the controller address, port, and network connection.".to_owned()
            } else {
                issue.message.to_owned()
            },
        })
        .collect::<Vec<_>>();

    if let Some(failure) = latest_connection_failure(connection_events)
        && failure.error_code.as_deref() == Some("lihuiyu_incompatible_windows_driver")
    {
        issues.retain(|issue| issue.code != "no_grbl_response");
        issues.insert(
            0,
            KnownIssueWarning {
                code: "lihuiyu_incompatible_windows_driver".to_owned(),
                severity: "warning".to_owned(),
                message: connection_failure_summary(failure),
            },
        );
    } else if let Some(failure) = latest_connection_failure(connection_events)
        && matches!(machine.transport_kind.as_deref(), Some("tcp" | "udp"))
    {
        issues.retain(|issue| issue.code != "no_grbl_response");
        issues.insert(
            0,
            KnownIssueWarning {
                code: failure
                    .error_code
                    .clone()
                    .unwrap_or_else(|| "network_connection_failed".to_owned()),
                severity: "warning".to_owned(),
                message: connection_failure_summary(failure),
            },
        );
    } else if let Some(failure) = latest_connection_failure(connection_events)
        && let Some(
            code @ ("serial_status_write_failed"
            | "serial_open_no_response"
            | "serial_data_no_status"
            | "serial_protocol_unrecognized"),
        ) = failure.error_code.as_deref()
    {
        issues.retain(|issue| issue.code != "no_grbl_response");
        issues.insert(
            0,
            KnownIssueWarning {
                code: code.to_owned(),
                severity: "warning".to_owned(),
                message: connection_failure_summary(failure),
            },
        );
    } else if let Some(failure) = latest_connection_failure(connection_events)
        && failure.stage == "open_failed"
        && failure.transport_kind.as_deref() != Some("usb")
    {
        issues.retain(|issue| issue.code != "no_grbl_response");
        issues.insert(
            0,
            KnownIssueWarning {
                // An open failure can also come from configuring the driver.
                // Reserve unavailable for the transport's explicit classification.
                code: failure
                    .error_code
                    .clone()
                    .unwrap_or_else(|| "serial_open_failed".to_owned()),
                severity: "warning".to_owned(),
                message: connection_failure_summary(failure),
            },
        );
    }

    if let Some(failure) = attempt_events
        .iter()
        .rev()
        .find(|event| event.stage == "home_on_connect_failed")
    {
        issues.push(KnownIssueWarning {
            code: "home_on_connect_failed".to_owned(),
            severity: "warning".to_owned(),
            message: format!(
                "Home on connect failed after the controller connected: {}",
                connection_failure_summary(failure)
            ),
        });
    }

    issues
}

fn write_report_zip(
    path: &Path,
    report_bytes: &[u8],
    name: &str,
    attachment: &[u8],
) -> ServiceResult<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let temp = tempfile::NamedTempFile::new_in(parent)?;
    {
        let file = temp.as_file();
        let mut zip = zip::ZipWriter::new(file);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zip.start_file("report.json", options)
            .map_err(|e| ServiceError::persistence(format!("Failed to create report zip: {e}")))?;
        zip.write_all(report_bytes)?;
        zip.start_file(name, options)
            .map_err(|e| ServiceError::persistence(format!("Failed to create report zip: {e}")))?;
        zip.write_all(attachment)?;
        zip.finish()
            .map_err(|e| ServiceError::persistence(format!("Failed to finish report zip: {e}")))?;
    }
    temp.persist(path)
        .map_err(|e| ServiceError::persistence(format!("Failed to save report: {}", e.error)))?;
    Ok(())
}

pub(super) fn write_file_atomic(path: &Path, bytes: &[u8]) -> ServiceResult<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let temp = tempfile::NamedTempFile::new_in(parent)?;
    {
        let mut file = temp.as_file();
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    temp.persist(path)
        .map_err(|e| ServiceError::persistence(format!("Failed to save report: {}", e.error)))?;
    Ok(())
}

pub fn default_report_filename(kind: FeedbackKind, attached_project: bool) -> String {
    let stamp = Utc::now().format("%Y%m%d-%H%M%S-%3f");
    let suffix = if attached_project { "zip" } else { "json" };
    format!("beambench-report-{}-{stamp}.{suffix}", kind.as_str())
}

fn feedback_history_path() -> ServiceResult<PathBuf> {
    persist::data_dir()
        .map(|path| path.join("feedback_history.jsonl"))
        .ok_or_else(|| ServiceError::persistence("Could not determine app data directory"))
}

fn append_feedback_history(entry: FeedbackHistoryEntry) -> ServiceResult<()> {
    let path = feedback_history_path()?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    let mut entries = read_feedback_history(&path);
    entries.push(entry);
    if entries.len() > FEEDBACK_HISTORY_MAX_ENTRIES {
        entries.drain(0..entries.len() - FEEDBACK_HISTORY_MAX_ENTRIES);
    }

    let mut payload = String::new();
    for entry in entries {
        let line = serde_json::to_string(&entry).map_err(|e| {
            ServiceError::internal(format!("Failed to serialize feedback history: {e}"))
        })?;
        payload.push_str(&line);
        payload.push('\n');
    }
    write_file_atomic(&path, payload.as_bytes())
}

fn read_feedback_history(path: &Path) -> Vec<FeedbackHistoryEntry> {
    fs::read_to_string(path)
        .ok()
        .map(|content| {
            content
                .lines()
                .filter_map(|line| serde_json::from_str(line).ok())
                .collect()
        })
        .unwrap_or_default()
}

pub fn delete_included_panic_files(ctx: &ServiceContext, panics: &[DiagnosticPanic]) {
    let panic_keys: std::collections::HashSet<(&str, &str)> = panics
        .iter()
        .map(|panic| (panic.ts.as_str(), panic.message.as_str()))
        .collect();
    let remaining = ctx
        .recent_panic_reports()
        .into_iter()
        .filter(|stored| {
            let included =
                panic_keys.contains(&(stored.report.ts.as_str(), stored.report.message.as_str()));
            if included {
                let _ = fs::remove_file(&stored.path);
            }
            !included
        })
        .collect();
    ctx.set_panic_reports(remaining);
}

pub fn load_panic_reports_from_dir(dir: &Path) -> Vec<crate::context::StoredPanicReport> {
    let cutoff = Utc::now() - chrono::Duration::days(7);
    let mut entries = fs::read_dir(dir)
        .ok()
        .into_iter()
        .flat_map(|entries| entries.filter_map(Result::ok))
        .filter_map(|entry| {
            let path = entry.path();
            if fs::metadata(&path)
                .ok()
                .is_some_and(|metadata| metadata.len() > MAX_PANIC_REPORT_FILE_BYTES)
            {
                return None;
            }
            let content = fs::read_to_string(&path).ok()?;
            let report: DiagnosticPanic = serde_json::from_str(&content).ok()?;
            let parsed = DateTime::parse_from_rfc3339(&report.ts)
                .ok()
                .map(|ts| ts.with_timezone(&Utc))?;
            if parsed < cutoff {
                let _ = fs::remove_file(&path);
                return None;
            }
            let report = scrub_deserialized(&report).ok()?;
            Some(crate::context::StoredPanicReport { report, path })
        })
        .collect::<Vec<_>>();
    entries.sort_by(|a, b| b.report.ts.cmp(&a.report.ts));
    entries.truncate(50);
    entries
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_common::feedback::{DiagnosticTerminalJob, FeedbackSourceContext};
    use beambench_common::machine::{
        JobProgress, JobProgressBucket, JobState, MachineRunState, SessionState,
    };
    use beambench_common::{ConsoleDirection, ConsoleEntry};
    use beambench_core::Project;
    use std::io::Read;
    use tempfile::TempDir;

    #[test]
    fn plain_active_errors_keep_the_entire_message() {
        for line in [
            "The controller restarted during the job.",
            "Job streaming tick failed: transport error",
        ] {
            let entry = log_entry_from_active_error(&ActiveErrorEntry {
                ts: Utc::now(),
                line: line.into(),
            });
            assert_eq!(entry.message, line);
            assert_eq!(entry.level, "ERROR");
            assert_eq!(entry.target, "beambench");
        }
    }

    #[test]
    fn startup_logs_and_full_error_history_stay_within_the_intake_limit() {
        let ctx = ServiceContext::new();
        for i in 0..200 {
            ctx.push_error_at(format!("ERROR controller: error {i}"), Utc::now());
        }
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("startup.previous.log"), "prior launch").unwrap();
        fs::write(dir.path().join("startup.log"), "current launch").unwrap();
        let startup_logs = startup_log_entries(dir.path());
        let mut logs = active_error_entries(&ctx);
        logs.extend(startup_logs);
        assert_eq!(logs.len(), 102);
        assert_eq!(logs[0].message, "error 100");
        assert_eq!(logs[99].message, "error 199");
        assert_eq!(logs[100].message, "prior launch");
        assert_eq!(logs[101].message, "current launch");
    }

    #[test]
    fn startup_diagnostics_include_both_launches_with_bounded_scrubbed_output() {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join("startup.previous.log"),
            "Failed to initialize GTK",
        )
        .unwrap();
        let mut large = b"app_version=0.2.26\n".to_vec();
        large.extend(vec![b'x'; MAX_STARTUP_LOG_BYTES as usize * 4]);
        large.extend(b"\ncolrv1 assertion at /home/alice/photo.jpg\n");
        fs::write(dir.path().join("startup.log"), large).unwrap();
        let entries: Vec<DiagnosticLogEntry> =
            scrub_deserialized(&startup_log_entries(dir.path())).unwrap();
        assert_eq!(entries.len(), 2);
        assert!(entries[0].message.contains("Failed to initialize GTK"));
        assert!(entries[1].message.contains("app_version=0.2.26"));
        assert!(entries[1].message.contains("middle of startup log omitted"));
        assert!(entries[1].message.contains("colrv1 assertion"));
        assert!(!entries[1].message.contains("alice"));
        assert!(entries[1].message.len() < MAX_STARTUP_LOG_BYTES as usize + 200);
        assert!(startup_log_entries(&dir.path().join("missing")).is_empty());
    }

    fn bug_input() -> FeedbackReportInput {
        FeedbackReportInput {
            kind: FeedbackKind::Bug,
            title: Some("Bug".to_owned()),
            description: Some("Something failed".to_owned()),
            notes: None,
            reply_to_email: Some("support@example.com".to_owned()),
            include_project_file: false,
            source_context: Some(FeedbackSourceContext {
                source: "help_menu".to_owned(),
                error_message: None,
                stack: None,
                feature: None,
                correlation_ts: None,
                ..FeedbackSourceContext::default()
            }),
        }
    }

    fn successful_job_compatibility_input() -> FeedbackReportInput {
        FeedbackReportInput {
            kind: FeedbackKind::Connectivity,
            title: Some("Successful job compatibility check".to_owned()),
            description: None,
            notes: None,
            reply_to_email: None,
            include_project_file: false,
            source_context: Some(FeedbackSourceContext {
                source: "post_job_prompt".to_owned(),
                error_message: None,
                stack: None,
                feature: Some("job_compatibility_success".to_owned()),
                correlation_ts: Some("2026-05-14T12:34:56Z".to_owned()),
                ..FeedbackSourceContext::default()
            }),
        }
    }

    fn grbl_diagnostic_context() -> ServiceContext {
        let profile = MachineProfile {
            default_baud_rate: 9_600,
            ..MachineProfile::default()
        };
        ServiceContext::with_settings(beambench_core::AppSettings {
            active_profile_id: Some(profile.id),
            machine_profiles: vec![profile],
            ..beambench_core::AppSettings::default()
        })
    }

    fn key_paths(
        value: &serde_json::Value,
        prefix: &str,
        out: &mut std::collections::BTreeSet<String>,
    ) {
        match value {
            serde_json::Value::Object(map) => {
                for (key, inner) in map {
                    let path = format!("{prefix}/{key}");
                    out.insert(path.clone());
                    key_paths(inner, &path, out);
                }
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    key_paths(item, &format!("{prefix}[]"), out);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn bug_report_mentions_job_recovery_state() {
        use crate::ops::job_recovery::store::{self, tests as store_tests};
        use beambench_grbl::{RestartKind, RestartPoint};
        let _guard = crate::test_support::PersistTestGuard::new();
        let ctx = grbl_diagnostic_context();
        let find = |bundle: &DiagnosticBundleV1| {
            bundle
                .known_issues
                .iter()
                .find(|issue| issue.code == "job_recovery")
                .cloned()
        };

        // Nothing saved: no line, and this is the key set before the change.
        let before = serde_json::to_value(build_bundle(&bug_input(), &ctx).unwrap()).unwrap();
        assert!(
            before["known_issues"]
                .as_array()
                .unwrap()
                .iter()
                .all(|issue| issue["code"] != "job_recovery")
        );
        let mut before_keys = std::collections::BTreeSet::new();
        key_paths(&before, "", &mut before_keys);

        // A stopped job with a recovery set.
        let job_id = uuid::Uuid::new_v4();
        let mut record = store_tests::record(job_id);
        record.project_name = "Private Name".into();
        record.line_count = 200;
        record.profile_id = ctx
            .settings
            .lock()
            .unwrap()
            .active_profile_id
            .unwrap()
            .to_string();
        record.index.restart_points = [10usize, 60, 120]
            .into_iter()
            .map(|line| RestartPoint {
                line,
                kind: RestartKind::VectorPath,
                segment: 0,
                air_assist_on: false,
            })
            .collect();
        store_tests::write_gcode();
        store::begin(&record).unwrap();
        store::write_bookmark(&store::Bookmark {
            format_version: store::FORMAT_VERSION,
            job_id,
            written_at: Utc::now(),
            acked_line: 70,
            last_machine_xy: None,
            position_acked_line: None,
            feed_override: 100,
            spindle_override: 100,
            stopped_by_job_content: false,
        })
        .unwrap();
        *ctx.job_recovery_last_check.lock().unwrap() =
            Some("start: blocked (position_mismatch)".into());

        let bundle = build_bundle(&bug_input(), &ctx).unwrap();
        let issue = find(&bundle).expect("a job recovery line");
        assert_eq!(
            issue.message,
            format!(
                "Job recovery: set present, job {job_id}, 35% done, can continue, suggested restart line 60, last check: start: blocked (position_mismatch)"
            )
        );
        let text = serde_json::to_string(&bundle).unwrap();
        assert!(!text.contains("Private Name"));
        assert!(!text.contains("job.gcode"));

        // No new keys anywhere except inside the existing known_issues items.
        let after = serde_json::to_value(&bundle).unwrap();
        let mut after_keys = std::collections::BTreeSet::new();
        key_paths(&after, "", &mut after_keys);
        let added: Vec<_> = after_keys.difference(&before_keys).cloned().collect();
        assert!(
            added.iter().all(|key| matches!(
                key.as_str(),
                "/known_issues[]/code" | "/known_issues[]/message" | "/known_issues[]/severity"
            )),
            "only the existing known issue fields may appear, got {added:?}"
        );
        assert!(
            before_keys
                .iter()
                .all(|key| after_keys.contains(key) || key.starts_with("/known_issues[]"))
        );

        // A set from another machine names its blocker.
        let mut other = record.clone();
        other.profile_id = "another-machine".into();
        store::begin(&other).unwrap();
        let message = find(&build_bundle(&bug_input(), &ctx).unwrap())
            .unwrap()
            .message;
        assert!(message.contains("blocker different_machine"), "{message}");

        // Discarding the set removes the line again.
        store::discard().unwrap();
        assert!(find(&build_bundle(&bug_input(), &ctx).unwrap()).is_none());

        // Discard in the app also forgets the last check, so a later set
        // never reports one made for another job.
        store_tests::write_gcode();
        store::begin(&record).unwrap();
        crate::ops::job_recovery::continue_job::discard_job_recovery(&ctx).unwrap();
        assert!(find(&build_bundle(&bug_input(), &ctx).unwrap()).is_none());
        store_tests::write_gcode();
        store::begin(&record).unwrap();
        let message = find(&build_bundle(&bug_input(), &ctx).unwrap())
            .unwrap()
            .message;
        assert!(message.ends_with("last check: none"), "{message}");

        // So does starting a new job.
        *ctx.job_recovery_last_check.lock().unwrap() = Some("check: ok".into());
        crate::ops::job_recovery::live::discard_for_new_job(&ctx);
        store_tests::write_gcode();
        store::begin(&record).unwrap();
        let message = find(&build_bundle(&bug_input(), &ctx).unwrap())
            .unwrap()
            .message;
        assert!(message.ends_with("last check: none"), "{message}");

        // No set, but the last job could not be recorded: why it can't
        // continue, in the same item shape.
        store::discard().unwrap();
        *ctx.job_recovery_blocker.lock().unwrap() =
            Some(crate::ops::job_recovery::ContinueBlocker::NoHomeSwitches);
        let issue = find(&build_bundle(&bug_input(), &ctx).unwrap())
            .expect("the reason the last job cannot continue");
        assert_eq!(
            issue.message,
            "Job recovery: no set, last job cannot continue: blocker no_home_switches"
        );
        assert_eq!(issue.severity, "info");
    }

    #[test]
    fn brltty_hint_requires_running_process_and_unavailable_linux_usb_serial_port() {
        let ctx = grbl_diagnostic_context();
        ctx.push_connection_event(
            "open_failed",
            Some("/dev/ttyUSB0".into()),
            Some(115200),
            None,
            Some("Device or resource busy".into()),
        );
        let events = ctx.recent_connection_events();
        let machine = build_machine_diagnostics(&ctx, &[], &events);
        let system = DiagnosticSystem {
            os: "linux".into(),
            brltty_running: Some(true),
            ..Default::default()
        };
        let port = diagnostic_port(
            PortInfo {
                port_name: "/dev/ttyUSB0".into(),
                description: String::new(),
                manufacturer: String::new(),
                vid: Some(0x1a86),
                pid: Some(0x7523),
            },
            None,
        );
        assert!(possible_brltty_conflict(
            &system,
            &machine,
            std::slice::from_ref(&port),
            &events
        ));
        // A port that simply went away, with no failure recorded, is an
        // ordinary disconnect (job finished, laser switched off) and must not
        // be blamed on brltty.
        assert!(!possible_brltty_conflict(&system, &machine, &[], &[]));
        // The same disappearance *with* a failed reconnect is the real symptom.
        assert!(possible_brltty_conflict(&system, &machine, &[], &events));
        assert!(!possible_brltty_conflict(
            &system,
            &machine,
            std::slice::from_ref(&port),
            &[]
        ));
        for running in [Some(false), None] {
            assert!(!possible_brltty_conflict(
                &DiagnosticSystem {
                    brltty_running: running,
                    ..system.clone()
                },
                &machine,
                &[],
                &events
            ));
        }
        for os in ["macos", "windows"] {
            assert!(!possible_brltty_conflict(
                &DiagnosticSystem {
                    os: os.into(),
                    ..system.clone()
                },
                &machine,
                &[],
                &events
            ));
        }
        for other in [
            DiagnosticMachine {
                connected: true,
                ..machine.clone()
            },
            DiagnosticMachine {
                session_state: DiagnosticSessionState::Connecting,
                ..machine.clone()
            },
            DiagnosticMachine {
                transport_kind: Some("tcp".into()),
                ..machine.clone()
            },
            DiagnosticMachine {
                port_name: Some("/dev/ttyS0".into()),
                ..machine.clone()
            },
            DiagnosticMachine::default(),
        ] {
            assert!(!possible_brltty_conflict(&system, &other, &[], &events));
        }
        let mut permission_error = events;
        permission_error.last_mut().unwrap().error = Some("Permission denied".into());
        assert!(!possible_brltty_conflict(
            &system,
            &machine,
            &[],
            &permission_error
        ));
    }

    #[test]
    fn brltty_hint_stays_silent_on_an_ordinary_power_off() {
        // Ubuntu and Mint run brltty by default, so a normal end-of-job
        // disconnect must not accuse the user's braille service.
        let ctx = grbl_diagnostic_context();
        ctx.push_connection_event(
            "open_attempt",
            Some("/dev/ttyUSB0".into()),
            Some(115200),
            None,
            None,
        );
        ctx.push_connection_event(
            "connected",
            Some("/dev/ttyUSB0".into()),
            Some(115200),
            None,
            None,
        );
        ctx.push_connection_event(
            "ready",
            Some("/dev/ttyUSB0".into()),
            Some(115200),
            None,
            None,
        );
        let events = ctx.recent_connection_events();
        let machine = build_machine_diagnostics(&ctx, &[], &events);
        let system = DiagnosticSystem {
            os: "linux".into(),
            brltty_running: Some(true),
            ..Default::default()
        };
        // The laser is off: its port is gone, and nothing failed.
        assert!(!possible_brltty_conflict(&system, &machine, &[], &events));
    }

    #[test]
    fn brltty_hint_ignores_an_open_failure_on_a_port_that_is_still_present() {
        // A wrong-baud or unrelated open failure against a port that is still
        // enumerated has some other cause.
        let ctx = grbl_diagnostic_context();
        ctx.push_connection_event(
            "open_failed",
            Some("/dev/ttyUSB0".into()),
            Some(115200),
            None,
            Some("Input/output error".into()),
        );
        let events = ctx.recent_connection_events();
        let machine = build_machine_diagnostics(&ctx, &[], &events);
        let system = DiagnosticSystem {
            os: "linux".into(),
            brltty_running: Some(true),
            ..Default::default()
        };
        let port = diagnostic_port(
            PortInfo {
                port_name: "/dev/ttyUSB0".into(),
                description: String::new(),
                manufacturer: String::new(),
                vid: Some(0x1a86),
                pid: Some(0x7523),
            },
            None,
        );
        assert!(!possible_brltty_conflict(
            &system,
            &machine,
            std::slice::from_ref(&port),
            &events
        ));
    }

    #[test]
    fn limited_compatibility_reports_omit_brltty_details() {
        let ctx = grbl_diagnostic_context();
        let mut bundle = build_bundle(&bug_input(), &ctx).unwrap();
        bundle.system.brltty_running = Some(true);
        bundle.system.brltty_version = Some("6.4".into());
        minimize_successful_job_compatibility_bundle(&mut bundle);
        assert!(bundle.system.brltty_running.is_none());
        assert!(bundle.system.brltty_version.is_none());
    }

    #[test]
    fn missing_banner_does_not_imply_no_response_in_a_validated_live_session() {
        let ctx = grbl_diagnostic_context();
        ctx.push_connection_event(
            "transport_open",
            Some("COM5".to_owned()),
            Some(115_200),
            None,
            None,
        );
        let events = ctx.recent_connection_events();
        let mut machine = build_machine_diagnostics(&ctx, &[], &events);
        for state in [
            DiagnosticSessionState::Connected,
            DiagnosticSessionState::Streaming,
        ] {
            machine.session_state = state;
            assert!(
                known_issues_for(&machine, &events)
                    .iter()
                    .all(|issue| issue.code != "no_grbl_response")
            );
        }
    }

    #[test]
    fn connection_summary_keeps_usb_identifiers_after_disconnect() {
        let ctx = grbl_diagnostic_context();
        ctx.push_usb_connection_event(
            "transport_open",
            "usb-device".to_owned(),
            0x1a86,
            0x5512,
            Some("WinUSB".to_owned()),
            None,
            None,
            None,
        );
        let mut connected = ctx.recent_connection_events().pop().unwrap();
        connected.stage = "connected".to_owned();
        connected.transport_kind = Some("usb_packet".to_owned());
        connected.vendor_id = None;
        connected.product_id = None;
        connected.usb_driver = None;
        ctx.push_connection_event_entry(connected);
        let snapshot = get_connection_diagnostics(&ctx).unwrap();
        assert_eq!(snapshot.machine.port_vendor_id.as_deref(), Some("0x1a86"));
        assert_eq!(snapshot.machine.port_product_id.as_deref(), Some("0x5512"));
        assert_eq!(snapshot.machine.baud_rate, None);
    }

    #[test]
    fn no_response_warning_requires_a_connection_attempt() {
        let ctx = grbl_diagnostic_context();
        let machine = build_machine_diagnostics(&ctx, &[], &[]);
        assert!(
            known_issues_for(&machine, &[])
                .iter()
                .all(|issue| issue.code != "no_grbl_response")
        );
    }

    #[test]
    fn successful_handshake_survives_disconnect_but_not_a_new_attempt() {
        for endpoint in [
            ControllerConnectionEndpoint::Serial {
                port_name: "COM5".to_owned(),
                baud_rate: 9_600,
            },
            ControllerConnectionEndpoint::Tcp {
                host: "127.0.0.1".to_owned(),
                port: 23,
            },
        ] {
            let ctx = grbl_diagnostic_context();
            ctx.push_endpoint_connection_event("transport_open", &endpoint, None, None);
            ctx.push_endpoint_connection_event(
                "connected",
                &endpoint,
                Some("Controller handshake succeeded".to_owned()),
                None,
            );
            // An untyped later event must not erase the known transport.
            ctx.push_connection_event(
                "status_query",
                Some(endpoint.display_name()),
                None,
                None,
                None,
            );
            let snapshot = get_connection_diagnostics(&ctx).unwrap();
            assert!(!snapshot.machine.connected);
            assert_eq!(snapshot.machine.baud_rate, endpoint.baud_rate());
            assert_eq!(
                snapshot.machine.transport_kind,
                serialized_enum_string(endpoint.transport_kind())
            );
            assert!(
                snapshot
                    .machine
                    .handshake_message
                    .unwrap()
                    .contains("Last connection succeeded")
            );
            assert!(
                snapshot
                    .known_issues
                    .iter()
                    .all(|issue| issue.code != "no_grbl_response")
            );
            if matches!(endpoint, ControllerConnectionEndpoint::Tcp { .. }) {
                assert!(
                    snapshot
                        .known_issues
                        .iter()
                        .all(|issue| issue.code != "grbl_9600_baud")
                );
            }

            ctx.push_endpoint_connection_event("transport_open", &endpoint, None, None);
            let snapshot = get_connection_diagnostics(&ctx).unwrap();
            let warning = snapshot
                .known_issues
                .iter()
                .find(|issue| issue.code == "no_grbl_response")
                .unwrap();
            if matches!(endpoint, ControllerConnectionEndpoint::Tcp { .. }) {
                assert!(warning.message.contains("network"));
                assert!(!warning.message.contains("baud"));
                assert!(!warning.message.contains("USB"));
            }
            assert!(
                !snapshot
                    .machine
                    .handshake_message
                    .unwrap()
                    .contains("succeeded")
            );
        }
    }

    #[test]
    fn retained_ready_event_from_report_prevents_false_no_response_warning() {
        let ctx = grbl_diagnostic_context();
        ctx.push_connection_event(
            "transport_open",
            Some("127.0.0.1:23".to_owned()),
            None,
            None,
            None,
        );
        ctx.push_connection_event(
            "ready",
            Some("127.0.0.1:23".to_owned()),
            None,
            Some("GRBL session is ready".to_owned()),
            None,
        );
        let snapshot = get_connection_diagnostics(&ctx).unwrap();
        assert!(
            snapshot
                .known_issues
                .iter()
                .all(|issue| issue.code != "no_grbl_response")
        );
    }

    #[test]
    fn an_open_port_with_no_banner_is_a_handshake_failure() {
        let ctx = grbl_diagnostic_context();
        ctx.push_connection_event(
            "transport_open",
            Some("COM5".into()),
            Some(115_200),
            None,
            None,
        );
        ctx.push_connection_event(
            "banner_timeout",
            Some("COM5".into()),
            Some(115_200),
            None,
            Some("timeout".into()),
        );
        let bundle = preview_feedback_report(&ctx, bug_input()).unwrap();
        assert_eq!(
            bundle.machine.session_state,
            DiagnosticSessionState::HandshakeFailed
        );
    }

    #[test]
    fn new_serial_failure_does_not_inherit_an_old_network_success() {
        let ctx = grbl_diagnostic_context();
        let tcp = ControllerConnectionEndpoint::Tcp {
            host: "127.0.0.1".to_owned(),
            port: 23,
        };
        ctx.push_endpoint_connection_event("connected", &tcp, None, None);
        ctx.push_connection_event(
            "open_attempt",
            Some("COM5".to_owned()),
            Some(115_200),
            None,
            None,
        );
        ctx.push_connection_event(
            "open_failed",
            Some("COM5".to_owned()),
            Some(115_200),
            None,
            Some("permission denied".to_owned()),
        );
        let snapshot = get_connection_diagnostics(&ctx).unwrap();
        assert_ne!(snapshot.machine.transport_kind.as_deref(), Some("tcp"));
        assert_eq!(snapshot.machine.baud_rate, Some(115_200));
        assert_eq!(
            snapshot.machine.session_state,
            DiagnosticSessionState::Error
        );
        assert!(
            snapshot
                .known_issues
                .iter()
                .any(|issue| issue.code == "serial_open_failed")
        );
    }

    #[test]
    fn homing_failure_after_connect_is_not_a_network_failure() {
        let ctx = grbl_diagnostic_context();
        let endpoint = ControllerConnectionEndpoint::Tcp {
            host: "127.0.0.1".to_owned(),
            port: 8080,
        };
        ctx.push_endpoint_connection_event("connection_attempt", &endpoint, None, None);
        ctx.push_endpoint_connection_event("connected", &endpoint, None, None);
        ctx.push_connection_event(
            "home_on_connect_failed",
            None,
            None,
            None,
            Some("Home is not supported by the connected Gcode controller".to_owned()),
        );
        let snapshot = get_connection_diagnostics(&ctx).unwrap();
        assert_eq!(
            snapshot.machine.session_state,
            DiagnosticSessionState::Disconnected
        );
        assert_eq!(snapshot.known_issues.len(), 1);
        assert_eq!(snapshot.known_issues[0].code, "home_on_connect_failed");
        assert!(
            snapshot.known_issues[0]
                .message
                .contains("Home is not supported")
        );
        // A later successful connection must not inherit the old Home failure.
        ctx.push_endpoint_connection_event("connection_attempt", &endpoint, None, None);
        ctx.push_endpoint_connection_event("connected", &endpoint, None, None);
        assert!(
            get_connection_diagnostics(&ctx)
                .unwrap()
                .known_issues
                .is_empty()
        );
    }

    #[test]
    fn failed_network_attempt_preserves_transport_error_without_serial_advice() {
        for endpoint in [
            ControllerConnectionEndpoint::Tcp {
                host: "127.0.0.1".to_owned(),
                port: 23,
            },
            ControllerConnectionEndpoint::Udp {
                host: "127.0.0.1".to_owned(),
                port: 50200,
            },
        ] {
            let ctx = grbl_diagnostic_context();
            ctx.push_endpoint_connection_event("connection_attempt", &endpoint, None, None);
            ctx.push_endpoint_connection_event(
                "connection_failed",
                &endpoint,
                None,
                Some("Network controller did not reply".to_owned()),
            );
            let snapshot = get_connection_diagnostics(&ctx).unwrap();
            assert_eq!(snapshot.machine.baud_rate, None);
            assert_eq!(snapshot.known_issues.len(), 1);
            assert_eq!(snapshot.known_issues[0].code, "network_connection_failed");
            assert_eq!(
                snapshot.known_issues[0].message,
                "Network controller did not reply"
            );
        }
    }

    #[test]
    fn preview_builds_scrubbed_bundle_from_active_errors_and_panics() {
        let ctx = ServiceContext::new();
        let active_error_ts = DateTime::parse_from_rfc3339("2026-05-14T12:34:56Z")
            .unwrap()
            .with_timezone(&Utc);
        ctx.push_error_at(
            "WARN test: opened /Users/alice/Documents/a.lzrproj".to_owned(),
            active_error_ts,
        );
        ctx.push_connection_event(
            "open_failed",
            Some("/Users/alice/dev/cu.usbserial".to_owned()),
            Some(115200),
            None,
            Some("failed opening /Users/alice/dev/cu.usbserial".to_owned()),
        );
        ctx.set_panic_reports(vec![crate::context::StoredPanicReport {
            report: DiagnosticPanic {
                ts: Utc::now().to_rfc3339(),
                thread: Some("main".to_owned()),
                message: "panic at /Users/alice/Documents/a.lzrproj".to_owned(),
                location: None,
                backtrace: None,
                app_version: "0.1.0".to_owned(),
                os: "macOS".to_owned(),
                build_target: "aarch64-apple-darwin".to_owned(),
                git_sha: "abc123".to_owned(),
            },
            path: PathBuf::from("/tmp/panic.json"),
        }]);
        *ctx.project.lock().unwrap() = Some(Project::new("Example"));
        *ctx.project_path.lock().unwrap() = Some(PathBuf::from("/Users/alice/Documents/a.lzrproj"));

        let bundle = preview_feedback_report(&ctx, bug_input()).unwrap();
        let json = serde_json::to_string(&bundle).unwrap();

        assert!(!json.contains("alice"));
        assert!(json.contains("<userhome>/Documents/a.lzrproj"));
        assert_eq!(
            bundle
                .project_metadata
                .as_ref()
                .and_then(|metadata| metadata.project_path.as_deref()),
            None
        );
        assert_eq!(bundle.recent_logs.len(), 1);
        assert_eq!(bundle.recent_logs[0].ts, "2026-05-14T12:34:56+00:00");
    }

    #[test]
    fn preview_preserves_attempted_port_locale_and_unavailable_port_diagnostics() {
        let ctx = ServiceContext::new();
        ctx.settings.lock().unwrap().display_language = "fr".to_owned();
        ctx.push_connection_event(
            "open_failed",
            Some("COM5".to_owned()),
            Some(115_200),
            None,
            Some(
                "[serial_port_unavailable] Could not open COM5: Accès refusé. The port may be in use by another application or the controller may have been disconnected."
                    .to_owned(),
            ),
        );

        let bundle = preview_feedback_report(&ctx, bug_input()).unwrap();

        assert_eq!(bundle.system.locale.as_deref(), Some("fr"));
        assert_eq!(bundle.machine.port_name.as_deref(), Some("COM5"));
        assert_eq!(bundle.machine.baud_rate, Some(115_200));
        assert_eq!(bundle.machine.session_state, DiagnosticSessionState::Error);
        assert!(
            bundle
                .machine
                .handshake_message
                .as_deref()
                .is_some_and(|message| message.contains("could not open COM5"))
        );
        assert_eq!(
            bundle.connection_events[0].error_code.as_deref(),
            Some("serial_port_unavailable")
        );
        assert!(
            bundle
                .known_issues
                .iter()
                .any(|issue| issue.code == "serial_port_unavailable")
        );
    }

    #[test]
    fn manual_status_failure_uses_the_latest_probe_instead_of_driver_advice() {
        for (code, message) in [
            (
                "serial_open_no_response",
                "COM5 opened at 115200 baud. No data came back.",
            ),
            (
                "serial_data_no_status",
                "COM5 opened at 115200 baud. Data arrived without a valid GRBL status.",
            ),
        ] {
            let ctx = ServiceContext::new();
            ctx.push_connection_event(
                "open_failed",
                Some("COM1".into()),
                Some(9600),
                None,
                Some("[serial_port_unavailable] Busy".into()),
            );
            ctx.push_endpoint_connection_event(
                "manual_connect_failed",
                &ControllerConnectionEndpoint::Serial {
                    port_name: "COM5".into(),
                    baud_rate: 115_200,
                },
                Some(message.to_owned()),
                Some(format!("[{code}] {message}")),
            );
            let bundle = preview_feedback_report(&ctx, bug_input()).unwrap();
            assert_eq!(bundle.machine.handshake_message.as_deref(), Some(message));
            assert_eq!(bundle.machine.transport_kind.as_deref(), Some("serial"));
            assert!(
                bundle
                    .known_issues
                    .iter()
                    .any(|issue| issue.code == code && issue.message == message)
            );
            assert!(bundle.known_issues.iter().all(|issue| !matches!(
                issue.code.as_str(),
                "no_grbl_response" | "serial_port_unavailable"
            )));
        }
    }

    #[test]
    fn preview_distinguishes_an_open_but_silent_controller_from_a_driver_failure() {
        let ctx = ServiceContext::new();
        ctx.push_connection_event(
            "transport_open",
            Some("COM5".to_owned()),
            Some(115_200),
            Some("Serial transport opened".to_owned()),
            None,
        );
        ctx.push_connection_event(
            "auto_detect_failed",
            Some("COM5".to_owned()),
            Some(115_200),
            None,
            Some(
                "[serial_open_no_response] The serial port opened, but no supported controller replied."
                    .to_owned(),
            ),
        );

        let bundle = preview_feedback_report(&ctx, bug_input()).unwrap();

        assert_eq!(
            bundle.connection_events[1].error_code.as_deref(),
            Some("serial_open_no_response")
        );
        assert!(
            bundle
                .machine
                .handshake_message
                .as_deref()
                .is_some_and(|message| message.contains("opened COM5"))
        );
        assert!(
            bundle
                .known_issues
                .iter()
                .any(|issue| issue.code == "serial_open_no_response")
        );
        assert!(
            bundle
                .known_issues
                .iter()
                .all(|issue| issue.code != "serial_port_unavailable")
        );
    }

    #[test]
    fn preview_preserves_invalid_argument_open_failure_without_claiming_rx() {
        let ctx = ServiceContext::new();
        ctx.push_connection_event(
            "open_failed",
            Some("/dev/cu.usbserial-10".to_owned()),
            Some(115_200),
            None,
            Some("transport error: connection failed: Invalid argument".to_owned()),
        );
        let bundle = preview_feedback_report(&ctx, bug_input()).unwrap();
        assert_eq!(bundle.machine.session_state, DiagnosticSessionState::Error);
        assert_eq!(
            bundle.machine.handshake_message.as_deref(),
            Some("transport error: connection failed: Invalid argument")
        );
        assert!(bundle.known_issues.iter().all(|issue| {
            issue.code != "serial_protocol_unrecognized" && issue.code != "serial_open_no_response"
        }));
        assert_eq!(
            bundle.machine.port_name.as_deref(),
            Some("/dev/cu.usbserial-10")
        );
    }

    #[test]
    fn preview_preserves_report75_device_failure_without_claiming_port_contention() {
        // The original report did not retain the failing API. Exercise both its
        // localized error and the precise native error produced after this fix.
        for detail in [
            "Μια συσκευή που είναι συνδεδεμένη με το σύστημα δεν λειτουργεί.",
            "GetCommState failed: Μια συσκευή που είναι συνδεδεμένη με το σύστημα δεν λειτουργεί. (Windows error 31)",
            "SetCommState failed: A device attached to the system is not functioning. (Windows error 31)",
        ] {
            let ctx = ServiceContext::new();
            let message = format!("transport error: connection failed: {detail}");
            ctx.push_connection_event(
                "open_attempt",
                Some("COM4".to_owned()),
                Some(115_200),
                None,
                None,
            );
            ctx.push_connection_event(
                "open_failed",
                Some("COM4".to_owned()),
                Some(115_200),
                None,
                Some(message.clone()),
            );
            let bundle = preview_feedback_report(&ctx, bug_input()).unwrap();
            assert_eq!(bundle.machine.session_state, DiagnosticSessionState::Error);
            assert_eq!(
                bundle.machine.handshake_message.as_deref(),
                Some(message.as_str())
            );
            assert_eq!(bundle.machine.port_name.as_deref(), Some("COM4"));
            let issue = bundle
                .known_issues
                .iter()
                .find(|issue| issue.code == "serial_open_failed")
                .unwrap();
            assert_eq!(issue.message, message);
            assert!(bundle.known_issues.iter().all(|issue| !matches!(
                issue.code.as_str(),
                "serial_port_unavailable"
                    | "serial_open_no_response"
                    | "serial_protocol_unrecognized"
                    | "no_grbl_response"
            )));
            assert!(
                bundle
                    .connection_events
                    .iter()
                    .all(|event| event.stage != "status_query")
            );
        }
    }

    #[test]
    fn opening_a_different_port_times_out_after_a_silent_connection() {
        let ctx = ServiceContext::new();
        ctx.push_connection_event(
            "auto_detect_failed",
            Some("COM2".into()),
            Some(115_200),
            None,
            Some("[serial_open_no_response] No data".into()),
        );
        let error = "transport error: [serial_open_timeout] Could not open COM8: CreateFileW failed: Timeout (Windows error 121).";
        ctx.push_connection_event(
            "open_failed",
            Some("COM8".into()),
            Some(115_200),
            None,
            Some(error.into()),
        );
        let report = preview_feedback_report(&ctx, bug_input()).unwrap();
        assert_eq!(report.known_issues[0].code, "serial_open_timeout");
        assert_eq!(report.machine.port_name.as_deref(), Some("COM8"));
        assert!(report.known_issues[0].message.contains("Windows error 121"));
    }

    #[test]
    fn a_sleep_noted_after_a_failed_connection_does_not_hide_the_failure() {
        let ctx = ServiceContext::new();
        let message = "transport error: [serial_device_not_functioning] Could not start COM4: SetCommState failed: A device attached to the system is not functioning. (Windows error 31).";
        ctx.push_connection_event(
            "open_attempt",
            Some("COM4".to_owned()),
            Some(115_200),
            None,
            None,
        );
        ctx.push_connection_event(
            "open_failed",
            Some("COM4".to_owned()),
            Some(115_200),
            None,
            Some(message.to_owned()),
        );
        crate::power::record_sleep_gap(
            &ctx,
            &crate::power::SleepGap {
                from: "2026-12-07T10:24:20Z".parse().unwrap(),
                to: "2026-12-07T10:29:32Z".parse().unwrap(),
            },
        );

        let bundle = preview_feedback_report(&ctx, bug_input()).unwrap();

        assert_eq!(bundle.connection_events.len(), 3);
        assert_eq!(bundle.connection_events[2].stage, "system_resumed");
        assert_eq!(bundle.machine.session_state, DiagnosticSessionState::Error);
        assert_eq!(bundle.machine.port_name.as_deref(), Some("COM4"));
        assert_eq!(bundle.machine.handshake_message.as_deref(), Some(message));
        assert!(
            bundle
                .known_issues
                .iter()
                .any(|issue| issue.code == "serial_device_not_functioning")
        );
    }

    #[test]
    fn preview_classifies_report98_device_failure_and_keeps_the_failing_step() {
        let ctx = ServiceContext::new();
        let message = "transport error: [serial_device_not_functioning] Could not start COM4: SetCommState (CH340 initialization at 9600 baud) failed: Um dispositivo conectado ao sistema não está funcionando. (Windows error 31). Windows reported that the USB serial adapter is not functioning. Unplug the laser's USB cable and plug it back in, try a different USB port or cable, then try again. If it keeps failing, reinstall the laser's USB serial driver.";
        ctx.push_connection_event(
            "open_attempt",
            Some("COM4".to_owned()),
            Some(115_200),
            None,
            None,
        );
        ctx.push_connection_event(
            "open_failed",
            Some("COM4".to_owned()),
            Some(115_200),
            None,
            Some(message.to_owned()),
        );

        let bundle = preview_feedback_report(&ctx, bug_input()).unwrap();

        assert_eq!(
            bundle.connection_events[1].error_code.as_deref(),
            Some("serial_device_not_functioning")
        );
        assert_eq!(bundle.machine.handshake_message.as_deref(), Some(message));
        let issue = bundle
            .known_issues
            .iter()
            .find(|issue| issue.code == "serial_device_not_functioning")
            .unwrap();
        assert!(
            issue
                .message
                .contains("SetCommState (CH340 initialization at 9600 baud) failed: ")
        );
        assert!(issue.message.contains("(Windows error 31)"));
        assert!(!issue.message.contains("nother application"));
        assert!(bundle.known_issues.iter().all(|issue| !matches!(
            issue.code.as_str(),
            "serial_open_failed"
                | "serial_port_unavailable"
                | "serial_open_no_response"
                | "serial_protocol_unrecognized"
                | "no_grbl_response"
        )));
    }

    #[test]
    fn preview_preserves_unrecognized_serial_traffic_as_a_distinct_failure() {
        let ctx = ServiceContext::new();
        ctx.push_connection_event(
            "auto_detect_failed",
            Some("COM5".to_owned()),
            Some(115_200),
            None,
            Some(
                "[serial_protocol_unrecognized] The serial port returned data, but no supported controller protocol was recognized."
                    .to_owned(),
            ),
        );

        let bundle = preview_feedback_report(&ctx, bug_input()).unwrap();

        assert_eq!(
            bundle.connection_events[0].error_code.as_deref(),
            Some("serial_protocol_unrecognized")
        );
        assert!(
            bundle
                .known_issues
                .iter()
                .any(|issue| issue.code == "serial_protocol_unrecognized")
        );
        assert!(
            bundle
                .known_issues
                .iter()
                .all(|issue| issue.code != "serial_open_no_response")
        );
    }

    #[test]
    fn preview_preserves_incompatible_lihuiyu_windows_driver_diagnostics() {
        let ctx = ServiceContext::new();
        ctx.push_usb_connection_event(
            "open_failed",
            "usb-bus-PCIROOT(0)-ports-1".to_owned(),
            0x1a86,
            0x5512,
            Some("CH341PAR".to_owned()),
            None,
            Some("lihuiyu_incompatible_windows_driver".to_owned()),
            Some("[lihuiyu_incompatible_windows_driver] Beam Bench requires WinUSB".to_owned()),
        );

        let bundle = preview_feedback_report(&ctx, bug_input()).unwrap();

        assert_eq!(bundle.machine.transport_kind.as_deref(), Some("usb"));
        assert_eq!(bundle.machine.port_vendor_id.as_deref(), Some("0x1a86"));
        assert_eq!(bundle.machine.port_product_id.as_deref(), Some("0x5512"));
        assert_eq!(
            bundle.connection_events[0].usb_driver.as_deref(),
            Some("CH341PAR")
        );
        assert_eq!(
            bundle.connection_events[0].error_code.as_deref(),
            Some("lihuiyu_incompatible_windows_driver")
        );
        assert!(
            bundle
                .known_issues
                .iter()
                .any(|issue| issue.code == "lihuiyu_incompatible_windows_driver"
                    && issue.message.contains("CH341PAR")
                    && issue.message.contains("WinUSB"))
        );
    }

    #[test]
    fn help_menu_reports_and_saved_zip_include_scrubbed_frame_diagnostics() {
        let ctx = ServiceContext::new();
        ctx.record_frame_diagnostic(
            "rejected",
            json!({
                "error": "Example rejection at /Users/example/private/design.svg",
                "frame_mode": "rectangular", "job_console": ["G90", "M5"],
            }),
        );
        *ctx.project.lock().unwrap() = Some(Project::new("Frame diagnostics"));
        let mut input = bug_input();
        input.include_project_file = true;
        let bundle = preview_feedback_report(&ctx, input.clone()).unwrap();
        let log = bundle
            .recent_logs
            .iter()
            .find(|log| log.target == "beambench::frame")
            .unwrap();
        assert!(log.message.contains("rejected"));
        assert!(log.message.contains("G90"));
        assert!(!log.message.contains("/Users/example"));

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("frame-report.zip");
        save_feedback_report(&ctx, input, &path).unwrap();
        let mut archive = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
        let mut report = String::new();
        archive
            .by_name("report.json")
            .unwrap()
            .read_to_string(&mut report)
            .unwrap();
        let report: serde_json::Value = serde_json::from_str(&report).unwrap();
        assert!(
            report["bundle"]["recent_logs"]
                .as_array()
                .unwrap()
                .iter()
                .any(|log| log["target"] == "beambench::frame")
        );
    }

    #[test]
    fn a_report_from_a_bsl_laser_says_how_it_is_set_up_and_what_went_wrong() {
        use beambench_core::galvo::{GalvoProfileSettings, GalvoSource};
        let ctx = ServiceContext::new();
        // Any other machine adds nothing.
        let quiet = preview_feedback_report(&ctx, bug_input()).unwrap();
        assert!(
            !quiet
                .recent_logs
                .iter()
                .any(|log| log.target == "beambench::bsl")
        );

        let profile = MachineProfile {
            firmware_type: "bsl".to_owned(),
            galvo: Some(GalvoProfileSettings {
                other_bsl_machine: true,
                cover_check_disabled: true,
                g3_area_profile: Some("/Users/example/private/area.json".to_owned()),
                sources: vec![GalvoSource {
                    id: "fiber".to_owned(),
                    g3_laser_mode: Some(3),
                    fiber_power_map_percent: Some([87.0; 11]),
                    ..Default::default()
                }],
                ..Default::default()
            }),
            ..Default::default()
        };
        {
            let mut settings = ctx.settings.lock().unwrap();
            settings.active_profile_id = Some(profile.id);
            settings.machine_profiles.push(profile);
        }
        ctx.record_support_diagnostic(
            "beambench::bsl",
            "failed",
            json!({ "connect": "The laser did not answer the status request: timed out" }),
        );

        let bundle = preview_feedback_report(&ctx, bug_input()).unwrap();

        let lines: Vec<serde_json::Value> = bundle
            .recent_logs
            .iter()
            .filter(|log| log.target == "beambench::bsl")
            .map(|log| serde_json::from_str(&log.message).unwrap())
            .collect();
        let [failed, setup] = lines.as_slice() else {
            panic!("expected the failure and the setup: {lines:?}");
        };
        assert_eq!(failed["stage"], "failed");
        assert!(
            failed["context"]["connect"]
                .as_str()
                .unwrap()
                .contains("timed out")
        );
        let found = &setup["context"];
        assert_eq!(setup["stage"], "profile");
        assert_eq!(found["other_laser"], true);
        assert_eq!(found["sources"][0]["laser_mode"], 3);
        assert_eq!(found["sources"][0]["power_curve"], true);
        assert_eq!(found["source_switch"], false);
        assert_eq!(found["door_check_off"], true);
        assert_eq!(found["lens_maps"], false);
        assert_eq!(found["lens_settings"], true);
        // Where things are on this computer and what the curve holds stay out.
        let text = setup.to_string();
        assert!(
            !text.contains("/Users/example") && !text.contains("87"),
            "{text}"
        );
        let warned = bundle
            .recent_logs
            .iter()
            .find(|log| log.target == "beambench::bsl")
            .unwrap();
        assert_eq!(warned.level, "WARN");
    }

    #[test]
    fn a_report_after_a_sliced_job_leaves_out_the_pass_the_website_does_not_know() {
        let ctx = ServiceContext::new();
        let mut progress = JobProgress::default();
        progress.state = JobState::Cancelled;
        progress.depth_pass = Some(beambench_common::DepthPassProgress {
            round: None,
            pass: 37,
            total: 300,
        });
        *ctx.last_terminal_job.lock().unwrap() = Some(DiagnosticTerminalJob {
            captured_at: Utc::now().to_rfc3339(),
            age_ms: None,
            relevant_to_report: None,
            reason: "cancelled".to_string(),
            progress: Some(progress),
            error: None,
            job_tick_loop_running: false,
            session_state: None,
            machine_run_state: None,
            job_console: Vec::new(),
            session_console: Vec::new(),
        });

        let bundle = preview_feedback_report(&ctx, bug_input()).unwrap();
        let retained = bundle.terminal_job.as_ref().expect("terminal job included");
        assert_eq!(
            retained.progress.as_ref().map(|progress| progress.state),
            Some(JobState::Cancelled)
        );
        let json = serde_json::to_string(&bundle).unwrap();
        assert!(!json.contains("depth_pass"), "{json}");
    }

    #[test]
    fn a_report_after_a_resend_leaves_out_the_count_the_website_does_not_know() {
        let ctx = ServiceContext::new();
        let mut progress = JobProgress::default();
        progress.state = JobState::Cancelled;
        progress.resent_line_batches = 2;
        *ctx.last_terminal_job.lock().unwrap() = Some(DiagnosticTerminalJob {
            captured_at: Utc::now().to_rfc3339(),
            age_ms: None,
            relevant_to_report: None,
            reason: "cancelled".to_string(),
            progress: Some(progress),
            error: None,
            job_tick_loop_running: false,
            session_state: None,
            machine_run_state: None,
            job_console: Vec::new(),
            session_console: Vec::new(),
        });

        let bundle = preview_feedback_report(&ctx, bug_input()).unwrap();
        let retained = bundle.terminal_job.as_ref().expect("terminal job included");
        assert_eq!(
            retained.progress.as_ref().map(|progress| progress.state),
            Some(JobState::Cancelled)
        );
        let json = serde_json::to_string(&bundle).unwrap();
        assert!(!json.contains("resent_line_batches"), "{json}");
    }

    #[test]
    fn old_job_notification_excludes_a_later_job_and_its_commands() {
        let ctx = ServiceContext::new();
        let mut input = bug_input();
        input.source_context = Some(beambench_common::feedback::FeedbackSourceContext {
            source: "error_toast".into(),
            feature: Some("job_failure".into()),
            correlation_ts: Some((Utc::now() - chrono::Duration::minutes(1)).to_rfc3339()),
            ..Default::default()
        });
        *ctx.last_terminal_job.lock().unwrap() = Some(DiagnosticTerminalJob {
            captured_at: Utc::now().to_rfc3339(),
            age_ms: None,
            relevant_to_report: None,
            reason: "terminal_progress".into(),
            progress: Some(JobProgress::default()),
            error: None,
            job_tick_loop_running: false,
            session_state: None,
            machine_run_state: None,
            job_console: Vec::new(),
            session_console: Vec::new(),
        });
        let bundle = build_bundle(&input, &ctx).unwrap();
        assert!(bundle.terminal_job.is_none());
        assert_eq!(bundle.recent_serial, Default::default());
    }

    #[test]
    fn preview_includes_retained_terminal_job_diagnostic() {
        let ctx = ServiceContext::new();
        let mut progress = JobProgress::default();
        progress.state = JobState::Failed;
        progress.error_message =
            Some("Controller reported Idle while bytes were pending".to_string());
        *ctx.last_terminal_job.lock().unwrap() = Some(DiagnosticTerminalJob {
            captured_at: Utc::now().to_rfc3339(),
            age_ms: None,
            relevant_to_report: None,
            reason: "fatal_tick_error".to_string(),
            progress: Some(progress),
            error: Some("serial read failed".to_string()),
            job_tick_loop_running: true,
            session_state: Some(SessionState::Running),
            machine_run_state: Some(MachineRunState::Run),
            job_console: vec![ConsoleEntry {
                timestamp: Utc::now(),
                direction: ConsoleDirection::Sent,
                content: "G1 X10".to_string(),
            }],
            session_console: vec![ConsoleEntry {
                timestamp: Utc::now(),
                direction: ConsoleDirection::Received,
                content: "error:2".to_string(),
            }],
        });

        let bundle = preview_feedback_report(&ctx, bug_input()).unwrap();
        let retained = bundle.terminal_job.expect("retained terminal job included");

        assert_eq!(retained.reason, "fatal_tick_error");
        assert_eq!(
            retained.progress.as_ref().map(|progress| progress.state),
            Some(JobState::Failed)
        );
        assert_eq!(retained.error.as_deref(), Some("serial read failed"));
        assert_eq!(retained.job_console[0].content, "G1 X10");
        assert_eq!(retained.session_console[0].content, "error:2");
    }

    #[test]
    fn preview_omits_console_content_from_stale_terminal_jobs() {
        let ctx = ServiceContext::new();
        *ctx.last_terminal_job.lock().unwrap() = Some(DiagnosticTerminalJob {
            captured_at: "2026-01-01T00:00:00Z".to_owned(),
            age_ms: None,
            relevant_to_report: None,
            reason: "completed".to_owned(),
            progress: Some(JobProgress::default()),
            error: None,
            job_tick_loop_running: false,
            session_state: Some(SessionState::Ready),
            machine_run_state: Some(MachineRunState::Idle),
            job_console: vec![ConsoleEntry {
                timestamp: Utc::now(),
                direction: ConsoleDirection::Sent,
                content: "G1 X10".to_owned(),
            }],
            session_console: vec![ConsoleEntry {
                timestamp: Utc::now(),
                direction: ConsoleDirection::Received,
                content: "ok".to_owned(),
            }],
        });

        let bundle = preview_feedback_report(&ctx, bug_input()).unwrap();
        let retained = bundle.terminal_job.expect("retained terminal job summary");

        assert_eq!(retained.relevant_to_report, Some(false));
        assert!(retained.age_ms.is_some_and(|age| age > 5 * 60 * 1_000));
        assert!(retained.job_console.is_empty());
        assert!(retained.session_console.is_empty());
    }

    #[test]
    fn compatibility_and_catalog_previews_exclude_design_and_trace_data() {
        let ctx = grbl_diagnostic_context();
        ctx.record_frame_diagnostic("started", json!({"job_console": ["G1 X10 Y20"]}));
        ctx.machine_coordinates_valid
            .store(true, std::sync::atomic::Ordering::Release);
        ctx.settings.lock().unwrap().display_language = "fr".to_owned();
        ctx.push_error("WARN test: project /Users/alice/secret.lzrproj".to_owned());
        ctx.push_connection_event(
            "ready",
            Some("/dev/cu.unique-device".to_owned()),
            Some(115_200),
            None,
            None,
        );
        *ctx.project.lock().unwrap() = Some(Project::new("Private artwork"));
        let mut progress = JobProgress::default();
        progress.state = JobState::Completed;
        progress.total_lines = 42;
        progress.buckets.push(JobProgressBucket {
            layer_id: "private-layer-id".to_owned(),
            cut_entry_id: "private-cut-id".to_owned(),
            segment_count: 12,
        });
        *ctx.last_terminal_job.lock().unwrap() = Some(DiagnosticTerminalJob {
            captured_at: "2026-05-14T12:34:56Z".to_owned(),
            age_ms: None,
            relevant_to_report: None,
            reason: "terminal_progress".to_owned(),
            progress: Some(progress),
            error: None,
            job_tick_loop_running: false,
            session_state: Some(SessionState::Ready),
            machine_run_state: Some(MachineRunState::Idle),
            job_console: vec![ConsoleEntry {
                timestamp: Utc::now(),
                direction: ConsoleDirection::Sent,
                content: "G1 X10 Y20".to_owned(),
            }],
            session_console: vec![],
        });

        let bundle = preview_feedback_report(&ctx, successful_job_compatibility_input()).unwrap();
        let terminal = bundle.terminal_job.as_ref().expect("completed job summary");

        assert!(bundle.system.locale.is_none());
        assert!(bundle.ports_detected.is_empty());
        assert!(bundle.connection_events.is_empty());
        assert_eq!(bundle.recent_serial, Default::default());
        assert!(bundle.recent_logs.is_empty());
        assert!(bundle.recent_panics.is_empty());
        assert!(bundle.project_metadata.is_none());
        assert!(!bundle.machine.machine_coordinates_valid);
        assert!(terminal.job_console.is_empty());
        assert!(terminal.session_console.is_empty());
        assert_eq!(
            terminal
                .progress
                .as_ref()
                .map(|progress| progress.total_lines),
            Some(42)
        );
        assert!(terminal.progress.as_ref().unwrap().buckets.is_empty());
        assert!(
            bundle
                .source_context
                .as_ref()
                .unwrap()
                .correlation_ts
                .is_none()
        );

        for feature in ["machine_preset_request", "machine_test_report"] {
            let mut input = successful_job_compatibility_input();
            input.source_context.as_mut().unwrap().feature = Some(feature.to_owned());
            let catalog = preview_feedback_report(&ctx, input).unwrap();
            assert!(catalog.terminal_job.is_none());
            assert!(catalog.project_metadata.is_none());
            assert!(!catalog.project_file_attached);
            assert!(catalog.recent_logs.is_empty());
            assert!(catalog.recent_panics.is_empty());
            assert!(catalog.connection_events.is_empty());
            assert!(catalog.ports_detected.is_empty());
            assert_eq!(catalog.recent_serial, Default::default());
            assert!(catalog.machine.profile_id.is_none());
            assert!(catalog.machine.profile_name.is_none());
            assert!(catalog.machine.port_name.is_none());
            assert!(catalog.machine.machine_position.is_none());
            assert!(
                catalog
                    .source_context
                    .as_ref()
                    .unwrap()
                    .correlation_ts
                    .is_none()
            );
            if feature == "machine_preset_request" {
                assert_eq!(catalog.machine, Default::default());
            } else {
                assert_eq!(catalog.machine.s_value_max, bundle.machine.s_value_max);
                assert!(catalog.machine.s_value_max.is_some());
                assert_eq!(catalog.machine.bed_width_mm, bundle.machine.bed_width_mm);
                assert_eq!(catalog.machine.firmware_type, bundle.machine.firmware_type);
            }
        }
    }

    #[test]
    fn machine_catalog_submissions_require_model_and_details_and_reject_attachments() {
        let ctx = grbl_diagnostic_context();
        for feature in ["machine_preset_request", "machine_test_report"] {
            let mut input = successful_job_compatibility_input();
            input.source_context.as_mut().unwrap().feature = Some(feature.to_owned());
            input.title = Some("  ".to_owned());
            // Privacy previews remain available before the form is complete.
            preview_feedback_report(&ctx, input.clone()).unwrap();
            assert!(
                validate_feedback_submission(&input)
                    .unwrap_err()
                    .to_string()
                    .contains("exact model")
            );
            input.title = Some("Sculpfun S9".to_owned());
            assert!(
                validate_feedback_submission(&input)
                    .unwrap_err()
                    .to_string()
                    .contains("details or test results")
            );
            input.notes =
                Some("Stock controller; connection passed; motion not tested.".to_owned());
            validate_feedback_submission(&input).unwrap();
            let request = build_submit_request_for_transport(&ctx, input.clone()).unwrap();
            let payload: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
            assert_eq!(payload["bundle"]["source_context"]["feature"], feature);
            assert_eq!(payload["project_file_attached"], false);
            assert!(payload["project_file_blob"].is_null());
            input.include_project_file = true;
            assert!(
                preview_feedback_report(&ctx, input)
                    .unwrap_err()
                    .to_string()
                    .contains("cannot be attached")
            );
        }
    }

    #[test]
    fn successful_job_compatibility_report_rejects_project_attachment() {
        let ctx = ServiceContext::new();
        let mut input = successful_job_compatibility_input();
        input.include_project_file = true;

        let error = preview_feedback_report(&ctx, input).unwrap_err();

        assert!(error.to_string().contains("cannot be attached"));
    }

    #[test]
    fn connection_submission_requires_controller_context() {
        let ctx = ServiceContext::new();
        let input = FeedbackReportInput {
            kind: FeedbackKind::Connectivity,
            title: Some("Connection problem".to_owned()),
            description: None,
            notes: None,
            reply_to_email: None,
            include_project_file: false,
            source_context: None,
        };

        let error = build_submit_request_for_transport(&ctx, input).unwrap_err();

        assert!(error.to_string().contains("Machine/controller model"));
    }

    #[test]
    fn successful_job_compatibility_submission_keeps_comment_optional() {
        let ctx = ServiceContext::new();

        let transport =
            build_submit_request_for_transport(&ctx, successful_job_compatibility_input()).unwrap();

        assert_eq!(transport.bundle.kind, FeedbackKind::Connectivity);
    }

    #[test]
    fn saved_report_writes_json_without_project_attachment() {
        let _guard = crate::test_support::PersistTestGuard::new();
        let ctx = ServiceContext::new();
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("report.json");

        let saved = save_feedback_report(&ctx, bug_input(), &path).unwrap();

        assert_eq!(saved.path, path.to_string_lossy());
        let json: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).expect("valid report json");
        assert!(json.get("project_file_blob").is_none());
    }

    #[test]
    fn saved_report_writes_zip_with_project_sibling_when_attached() {
        let _guard = crate::test_support::PersistTestGuard::new();
        let ctx = ServiceContext::new();
        *ctx.project.lock().unwrap() = Some(Project::new("Attached"));
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("report.zip");
        let mut input = bug_input();
        input.include_project_file = true;

        save_feedback_report(&ctx, input, &path).unwrap();

        let file = fs::File::open(&path).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        let mut report_json = String::new();
        archive
            .by_name("report.json")
            .unwrap()
            .read_to_string(&mut report_json)
            .unwrap();
        assert!(archive.by_name("project.lzrproj").is_ok());
        assert!(!report_json.contains("project_file_blob"));
    }

    #[test]
    fn boundary_submit_body_fits_under_server_cap_without_attachment() {
        let ctx = ServiceContext::new();
        let transport = build_submit_request_for_transport(&ctx, bug_input()).unwrap();
        assert!(transport.body.len() <= MAX_SUBMIT_BODY_BYTES);
        assert_eq!(transport.bundle.kind, FeedbackKind::Bug);
    }

    #[test]
    fn panic_payload_is_capped_before_submit_serialization() {
        let ctx = ServiceContext::new();
        let base_ts = DateTime::parse_from_rfc3339("2026-05-14T12:34:56Z")
            .unwrap()
            .with_timezone(&Utc);
        let reports = (0..50)
            .map(|index| crate::context::StoredPanicReport {
                report: DiagnosticPanic {
                    ts: (base_ts - chrono::Duration::seconds(index)).to_rfc3339(),
                    thread: Some("main".to_owned()),
                    message: format!("panic {index}"),
                    location: None,
                    backtrace: Some("x".repeat(64 * 1024)),
                    app_version: "0.1.0".to_owned(),
                    os: "macOS".to_owned(),
                    build_target: "aarch64-apple-darwin".to_owned(),
                    git_sha: "abc123".to_owned(),
                },
                path: PathBuf::from(format!("/tmp/panic-{index}.json")),
            })
            .collect();
        ctx.set_panic_reports(reports);

        let bundle = preview_feedback_report(&ctx, bug_input()).unwrap();
        let panic_bytes = serde_json::to_vec(&bundle.recent_panics).unwrap();
        assert!(panic_bytes.len() <= MAX_PANIC_REPORT_BUNDLE_BYTES);
        assert!(bundle.recent_panics.len() < 50);

        let transport = build_submit_request_for_transport(&ctx, bug_input()).unwrap();
        assert!(transport.body.len() <= MAX_SUBMIT_BODY_BYTES);
        assert_eq!(
            transport.bundle.recent_panics.len(),
            bundle.recent_panics.len()
        );
    }

    #[test]
    fn connecting_session_states_remain_in_progress() {
        assert_eq!(
            session_state_to_diagnostic(SessionState::Connecting),
            DiagnosticSessionState::Connecting
        );
        assert_eq!(
            session_state_to_diagnostic(SessionState::TransportOpen),
            DiagnosticSessionState::Connecting
        );
        assert_eq!(
            session_state_to_diagnostic(SessionState::WaitingForBanner),
            DiagnosticSessionState::Connecting
        );
    }

    #[test]
    fn no_response_warning_matches_profile_firmware_type_during_connection() {
        let issues = known_issues_for(
            &DiagnosticMachine {
                connected: false,
                model: Some("Preset Test".to_owned()),
                profile_id: None,
                profile_name: Some("Preset Test".to_owned()),
                profile_preset_id: None,
                profile_preset_version: None,
                firmware_type: Some("grbl".to_owned()),
                controller_family: None,
                controller_model: None,
                transport_kind: None,
                transfer_mode: None,
                s_value_max: None,
                homing_enabled: None,
                use_constant_power: None,
                emit_s_every_g1: None,
                use_g0_for_overscan: None,
                bed_width_mm: None,
                bed_height_mm: None,
                workspace_origin: None,
                max_speed_mm_min: None,
                controller_travel_x_mm: None,
                controller_homing_enabled: None,
                controller_homing_direction: None,
                controller_travel_y_mm: None,
                run_state: None,
                machine_position: None,
                work_position: None,
                machine_coordinates_valid: false,
                firmware_version: None,
                baud_rate: Some(115_200),
                port_name: None,
                port_vendor_id: None,
                port_product_id: None,
                session_state: DiagnosticSessionState::Connecting,
                handshake_message: None,
            },
            &[],
        );

        assert!(issues.iter().any(|issue| issue.code == "no_grbl_response"));
    }

    #[test]
    fn load_panic_reports_skips_oversized_files() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("large.json");
        fs::write(path, vec![b'x'; MAX_PANIC_REPORT_FILE_BYTES as usize + 1]).unwrap();

        let reports = load_panic_reports_from_dir(dir.path());

        assert!(reports.is_empty());
    }

    fn onboarding_input(notes: &str) -> FeedbackReportInput {
        FeedbackReportInput {
            kind: FeedbackKind::Connectivity,
            title: Some("Acme Laser 20W".to_owned()),
            description: None,
            notes: Some(notes.to_owned()),
            reply_to_email: None,
            include_project_file: false,
            source_context: Some(beambench_common::feedback::FeedbackSourceContext {
                source: "laser_onboarding".to_owned(),
                feature: Some("machine_onboarding".to_owned()),
                ..Default::default()
            }),
        }
    }

    fn seed_onboarding_session(ctx: &ServiceContext) {
        use beambench_common::onboarding::{
            HardwareSnapshot, MotionKind, ObservedSerialPort, ObservedUsbDevice,
            ObservedUsbInterface, OnboardingDossierInput, OnboardingPeripherals,
        };
        let before = HardwareSnapshot {
            taken_at: "2026-12-13T10:00:00Z".to_owned(),
            serial_ports: vec![ObservedSerialPort {
                port_name: "COM1".to_owned(),
                vid: None,
                pid: None,
                manufacturer: None,
                description: Some("Preexisting Port".to_owned()),
                driver: None,
            }],
            ..Default::default()
        };
        let after = HardwareSnapshot {
            taken_at: "2026-12-13T10:00:10Z".to_owned(),
            usb_devices: vec![
                ObservedUsbDevice {
                    vendor_id: 0x1234,
                    product_id: 0x5678,
                    device_class: 0xff,
                    device_subclass: 0,
                    device_protocol: 0,
                    manufacturer: Some("Acme".to_owned()),
                    product: Some("UnknownLaser".to_owned()),
                    interfaces: vec![ObservedUsbInterface {
                        number: 0,
                        class: 0xff,
                        subclass: 0,
                        protocol: 0,
                        name: None,
                    }],
                    bus_id: "1".to_owned(),
                    port_numbers: vec![2],
                    driver: None,
                    known_hint: None,
                },
                ObservedUsbDevice {
                    vendor_id: 0x05ac,
                    product_id: 0x12a8,
                    device_class: 0x00,
                    device_subclass: 0,
                    device_protocol: 0,
                    manufacturer: Some("Phone".to_owned()),
                    product: Some("UnrelatedPhone".to_owned()),
                    interfaces: Vec::new(),
                    bus_id: "1".to_owned(),
                    port_numbers: vec![3],
                    driver: None,
                    known_hint: None,
                },
            ],
            serial_ports: before.serial_ports.clone(),
            cameras: Vec::new(),
            network_interfaces: Vec::new(),
        };
        let enumerator = crate::ops::onboarding::FixedEnumerator::new([before, after]);
        crate::ops::onboarding::capture_baseline_with(ctx, &enumerator).unwrap();
        crate::ops::onboarding::capture_attached_and_triage_with(ctx, &enumerator).unwrap();
        crate::ops::onboarding::stage_dossier(
            ctx,
            OnboardingDossierInput {
                brand_and_model: "Acme Laser 20W".to_owned(),
                laser_sources: "20W diode".to_owned(),
                motion_kind: MotionKind::Gantry,
                workspace_mm: Some([400.0, 400.0]),
                peripherals: OnboardingPeripherals::default(),
                manual_url: None,
                willing_to_test: true,
                notes: "Log path /Users/alice/Downloads/manual.pdf".to_owned(),
            },
        )
        .unwrap();
    }

    #[test]
    fn onboarding_report_carries_machine_onboarding_entries_first() {
        let ctx = grbl_diagnostic_context();
        seed_onboarding_session(&ctx);
        let bundle = preview_feedback_report(&ctx, onboarding_input("New laser")).unwrap();
        assert!(!bundle.recent_logs.is_empty());
        assert!(
            bundle
                .recent_logs
                .iter()
                .all(|entry| entry.target == crate::ops::onboarding::ONBOARDING_LOG_TARGET)
        );
        assert!(
            bundle.recent_logs[0]
                .message
                .contains("\"kind\":\"triage\"")
        );
    }

    #[test]
    fn onboarding_report_excludes_preexisting_ports_unrelated_machine_and_project() {
        let ctx = grbl_diagnostic_context();
        seed_onboarding_session(&ctx);
        let bundle = preview_feedback_report(&ctx, onboarding_input("New laser")).unwrap();
        assert!(bundle.project_metadata.is_none());
        assert!(bundle.terminal_job.is_none());
        assert!(!bundle.project_file_attached);
        assert!(bundle.ports_detected.is_empty());
        assert!(bundle.connection_events.is_empty());
        assert_eq!(bundle.recent_serial, Default::default());
        assert_eq!(bundle.machine, Default::default());
        let json = serde_json::to_string(&bundle).unwrap();
        assert!(!json.contains("Preexisting Port"));
        assert!(!json.contains("COM1"));
        assert!(json.contains("UnknownLaser"));

        let mut with_project = onboarding_input("New laser");
        with_project.include_project_file = true;
        assert!(preview_feedback_report(&ctx, with_project).is_err());
    }

    #[test]
    fn onboarding_report_omits_excluded_diff_devices() {
        let ctx = grbl_diagnostic_context();
        seed_onboarding_session(&ctx);
        crate::ops::onboarding::set_excluded_devices(&ctx, vec!["usb:1:3:05ac:12a8".to_owned()])
            .unwrap();
        let bundle = preview_feedback_report(&ctx, onboarding_input("New laser")).unwrap();
        let json = serde_json::to_string(&bundle).unwrap();
        assert!(json.contains("UnknownLaser"));
        assert!(!json.contains("UnrelatedPhone"));
    }

    #[test]
    fn onboarding_report_scrubs_home_paths() {
        let ctx = grbl_diagnostic_context();
        seed_onboarding_session(&ctx);
        let bundle = preview_feedback_report(
            &ctx,
            onboarding_input("Saved at C:\\Users\\bob\\Desktop\\capture.txt"),
        )
        .unwrap();
        let json = serde_json::to_string(&bundle).unwrap();
        assert!(!json.contains("alice"));
        assert!(json.contains("<userhome>/Downloads/manual.pdf"));

        let transport = build_submit_request_for_transport(
            &ctx,
            onboarding_input("Saved at C:\\Users\\bob\\Desktop\\capture.txt"),
        )
        .unwrap();
        let body = String::from_utf8(transport.body).unwrap();
        assert!(!body.contains("alice"));
        assert!(!body.contains("bob"));
    }

    #[test]
    fn onboarding_evidence_survives_transport_and_redaction() {
        let ctx = grbl_diagnostic_context();
        seed_onboarding_session(&ctx);
        let mut input = onboarding_input("New laser");
        input.description = Some(
            serde_json::json!({
                "schema":"laser-evidence-v1", "controller":"private@example.org",
                "idle":{"samples":[{"ms":4,"length":42}]}, "verifiedSupport":false
            })
            .to_string(),
        );
        let transport = build_submit_request_for_transport(&ctx, input).unwrap();
        let parsed: SubmitFeedbackRequest = serde_json::from_slice(&transport.body).unwrap();
        let description = parsed.description.unwrap();
        assert!(!description.contains("private@example.org"));
        let data: serde_json::Value = serde_json::from_str(&description).unwrap();
        assert_eq!(data["idle"]["samples"][0]["length"], 42);
        assert_eq!(data["verifiedSupport"], false);
        assert!(!parsed.project_file_attached);
    }

    #[test]
    fn first_use_is_independent_of_onboarding_and_excludes_unrelated_data() {
        let ctx = grbl_diagnostic_context();
        let mut input = onboarding_input("Owner observed a difference");
        input.source_context.as_mut().unwrap().feature = Some("first_use".into());
        input.description = Some(r#"{"schema":"first-use-v1","sent":12}"#.into());
        let transport = build_submit_request_for_transport(&ctx, input.clone()).unwrap();
        let r: SubmitFeedbackRequest = serde_json::from_slice(&transport.body).unwrap();
        assert!(r.bundle.ports_detected.is_empty() && r.bundle.connection_events.is_empty());
        assert!(r.bundle.recent_logs.is_empty() && r.bundle.recent_panics.is_empty());
        assert!(r.bundle.project_metadata.is_none() && r.bundle.terminal_job.is_none());
        assert!(r.project_file_blob.is_none());
        assert!(r.description.unwrap().contains("first-use-v1"));
        input.include_project_file = true;
        assert!(build_submit_request_for_transport(&ctx, input).is_err());
    }

    #[test]
    fn onboarding_report_round_trips_through_the_strict_request_type() {
        let ctx = grbl_diagnostic_context();
        seed_onboarding_session(&ctx);
        let transport =
            build_submit_request_for_transport(&ctx, onboarding_input("New laser")).unwrap();
        let parsed: SubmitFeedbackRequest = serde_json::from_slice(&transport.body).unwrap();
        assert_eq!(parsed.schema_version, FEEDBACK_SCHEMA_VERSION);
        assert_eq!(parsed.kind, FeedbackKind::Connectivity);
        assert!(!parsed.project_file_attached);
        assert!(parsed.project_file_blob.is_none());
    }

    #[test]
    fn onboarding_report_at_its_caps_stays_under_the_submit_limit() {
        use beambench_common::onboarding::{
            HardwareDiff, OnboardingProbeStep, OnboardingTier, OnboardingTriageResult, ProbeOutcome,
        };
        let ctx = grbl_diagnostic_context();
        let steps: Vec<OnboardingProbeStep> = (0..40)
            .map(|_| OnboardingProbeStep {
                baud: 115_200,
                sent: "?".to_owned(),
                reply_printable: "x".repeat(1024),
                reply_hex: "78 ".repeat(1024),
                outcome: ProbeOutcome::UnrecognizedReply,
            })
            .collect();
        {
            let mut guard = ctx.onboarding_session.lock().unwrap();
            *guard = Some(crate::ops::onboarding::OnboardingSessionState {
                triage: Some(OnboardingTriageResult {
                    tier: OnboardingTier::UnknownProtocol,
                    summary_code: "onboarding.triage.unknown_usb".to_owned(),
                    matched_adapter: None,
                    driver_warning_code: None,
                    diff: HardwareDiff::default(),
                    fingerprint: None,
                    probe_transcript: steps,
                    parsed_grbl_settings: None,
                }),
                ..Default::default()
            });
        }
        let notes = "n".repeat(MAX_FEEDBACK_DESCRIPTION_CHARS);
        let transport = build_submit_request_for_transport(&ctx, onboarding_input(&notes)).unwrap();
        assert!(transport.body.len() < MAX_SUBMIT_BODY_BYTES);
        assert!(
            transport.bundle.recent_logs.len()
                <= crate::ops::onboarding::MAX_ONBOARDING_LOG_ENTRIES
        );
    }

    #[test]
    fn onboarding_archive_keeps_only_the_approved_attachment_and_the_report() {
        let _guard = crate::test_support::PersistTestGuard::new();
        let ctx = grbl_diagnostic_context();
        seed_onboarding_session(&ctx);
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("report.zip");
        let data = r#"{"schema":"beam-bench-transfers-v1","recordings":[]}"#;
        assert!(save_report_with_attachment(&ctx, bug_input(), &path, Some(data)).is_err());
        assert!(!path.exists());
        save_report_with_attachment(&ctx, onboarding_input("Details"), &path, Some(data)).unwrap();
        let mut archive = zip::ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
        assert_eq!(archive.len(), 2);
        assert!(archive.by_name("report.json").is_ok());
        let mut saved = String::new();
        archive
            .by_name("laser-transfers.json")
            .unwrap()
            .read_to_string(&mut saved)
            .unwrap();
        assert_eq!(saved, data);
    }

    #[test]
    fn onboarding_save_keeps_the_receipt_if_history_is_unwritable() {
        let _guard = crate::test_support::PersistTestGuard::new();
        let ctx = grbl_diagnostic_context();
        seed_onboarding_session(&ctx);
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("report.json");
        // A directory cannot be replaced by the history file on any platform.
        fs::create_dir_all(feedback_history_path().unwrap()).unwrap();
        let receipt = save_feedback_report(&ctx, onboarding_input("Details"), &path).unwrap();
        assert_eq!(receipt.path, path.to_string_lossy());
        let request: SubmitFeedbackRequest =
            serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(request.notes.as_deref(), Some("Details"));
    }

    #[test]
    fn onboarding_transport_scrubs_nested_strings_and_keeps_raw_probe_data_local() {
        use beambench_common::onboarding::{
            ObservedNetworkInterface, ObservedSerialPort, OnboardingProbeStep, ProbeOutcome,
        };
        let ctx = grbl_diagnostic_context();
        seed_onboarding_session(&ctx);
        let notes = r"C:\Users\MockPerson\Desktop\manual.pdf owner@example.org token=abc123";
        {
            let mut guard = ctx.onboarding_session.lock().unwrap();
            let session = guard.as_mut().unwrap();
            session.staged_dossier.as_mut().unwrap().notes = notes.into();
            let triage = session.triage.as_mut().unwrap();
            triage.fingerprint.as_mut().unwrap().reply_signature = Some("unit-id-543".into());
            triage.diff.serial_ports.push(ObservedSerialPort {
                port_name: "/dev/cu.usbserial-UNIQUE42".into(),
                vid: Some(0x0403),
                pid: Some(0x6001),
                manufacturer: None,
                description: None,
                driver: None,
            });
            triage
                .diff
                .network_interfaces
                .push(ObservedNetworkInterface {
                    name: "enx123456abcdef".into(),
                    ipv4_kind: "private".into(),
                    is_usb_like: true,
                });
            triage.probe_transcript.push(OnboardingProbeStep {
                baud: 115200,
                sent: "?".into(),
                reply_printable: "secret".into(),
                reply_hex: "73 65 63 72 65 74".into(),
                outcome: ProbeOutcome::UnrecognizedReply,
            });
        }
        let mut input = onboarding_input(notes);
        input.reply_to_email = Some("reply@example.org".into());
        input.source_context.as_mut().unwrap().stack = Some("unrelated".into());
        let transport = build_submit_request_for_transport(&ctx, input).unwrap();
        let body = String::from_utf8(transport.body).unwrap();
        for private in [
            "UNIQUE42",
            "MockPerson",
            "owner@example.org",
            "abc123",
            "unit-id-543",
            "enx123456abcdef",
            "secret",
            "73 65 63",
            "unrelated",
        ] {
            assert!(!body.contains(private), "{private}");
        }
        for expected in [
            "port-1",
            "interface-1",
            "reply@example.org",
            "probe_step",
            "manual.pdf",
        ] {
            assert!(body.contains(expected), "{expected}");
        }
        for entry in transport.bundle.recent_logs {
            serde_json::from_str::<serde_json::Value>(&entry.message).unwrap();
        }
    }

    fn aliencell_test_input() -> FeedbackReportInput {
        let mut input = successful_job_compatibility_input();
        input.title = Some("Aliencell E1".into());
        input.notes = Some("Connection only".into());
        input.source_context = Some(FeedbackSourceContext {
            feature: Some("machine_test_report".into()),
            source: "machine_preset_panel".into(),
            ..Default::default()
        });
        input
    }

    #[test]
    fn aliencell_wifi_report_uses_cached_controller_facts_without_a_job_or_device_identifiers() {
        use crate::aliencell_runtime::AliencellRuntimeSession;
        let mock = beambench_aliencell::mock::VirtualAliencell::start().unwrap();
        {
            let state = mock.state();
            let mut state = state.lock().unwrap();
            state.name = "private-name-123".into();
            state.firmware_version = "v1.1.4-private-build".into();
            state.laser_model = "E1-PW20-01".into();
        }
        let session =
            AliencellRuntimeSession::connect_with_config(mock.host(), mock.config()).unwrap();
        let profile = crate::ops::profiles::profile_from_preset_for_test("aliencell_e1_wifi");
        let ctx = ServiceContext::with_settings(beambench_core::AppSettings {
            active_profile_id: Some(profile.id),
            machine_profiles: vec![profile],
            ..Default::default()
        });
        *ctx.session.lock().unwrap() = Some(crate::runtime::MachineSessionHandle::AliencellWifi(
            Box::new(session),
        ));
        mock.state().lock().unwrap().refuse_command = Some("GetAllInfo".into());
        let preview = get_connection_diagnostics(&ctx).unwrap();
        let report = build_submit_request_for_transport(&ctx, aliencell_test_input()).unwrap();
        assert_eq!(preview.machine.firmware_version.as_deref(), Some("1.1.4"));
        assert_eq!(
            preview.machine.handshake_message,
            report.bundle.machine.handshake_message
        );
        assert!(report.bundle.terminal_job.is_none());
        let body = String::from_utf8(report.body).unwrap();
        for expected in [
            "1.1.4",
            "E1-PW20-01",
            "Last frame not requested",
            "frame=true",
            "jog=false",
            "pause/resume=false",
        ] {
            assert!(body.contains(expected), "{expected}");
        }
        for private in [
            "private-name-123",
            "private-build",
            "127.0.0.1",
            "BeamBench.al",
        ] {
            assert!(!body.contains(private), "{private}");
        }
        let successful =
            preview_feedback_report(&ctx, successful_job_compatibility_input()).unwrap();
        assert!(successful.machine.handshake_message.is_none());
        assert!(mock.uploaded_files().is_empty());
        assert!(mock.asked_commands().is_empty());
        if let Some(crate::runtime::MachineSessionHandle::AliencellWifi(session)) =
            ctx.session.lock().unwrap().as_mut()
        {
            let _ = session.disconnect();
        }
        let disconnected = preview_feedback_report(&ctx, aliencell_test_input()).unwrap();
        assert!(!disconnected.machine.connected);
        assert!(disconnected.machine.firmware_version.is_none());
        assert!(disconnected.machine.handshake_message.is_none());
    }

    #[test]
    fn aliencell_test_summary_excludes_freeform_module_and_usb_data() {
        assert_eq!(
            aliencell_version("Grbl 1.1h [help]").as_deref(),
            Some("1.1h")
        );
        assert_eq!(aliencell_version("192.168.2.10"), None);
        assert_eq!(aliencell_version("E1_V1.1.4").as_deref(), Some("1.1.4"));
        assert_eq!(aliencell_module("X1-Lite-PW40-01"), "X1-LITE-PW40-01");
        assert_eq!(aliencell_module("E1-PW10-personal"), "unrecognized");
        assert_eq!(aliencell_module("E1-IR3-01"), "E1-IR3-01");
        let settings = std::collections::HashMap::from([
            ("$30".into(), "1000.000".into()),
            ("$32".into(), "1".into()),
            ("id".into(), "secret".into()),
        ]);
        let summary = aliencell_usb_settings(&settings);
        assert!(summary.contains("$30=1000 $32=1"));
        assert!(!summary.contains("secret"));
    }

    #[test]
    fn aliencell_usb_test_report_only_includes_settings_after_handshake() {
        let profile = crate::ops::profiles::profile_from_preset_for_test("aliencell_e1_usb");
        let ctx = ServiceContext::with_settings(beambench_core::AppSettings {
            active_profile_id: Some(profile.id),
            machine_profiles: vec![profile],
            ..Default::default()
        });
        let mut transport = beambench_serial::MockSerialTransport::new("COM3");
        transport.enqueue_response("Grbl 1.1h ['$' for help]");
        transport.enqueue_response("$30=1000.000");
        transport.enqueue_response("$32=1");
        let mut session = beambench_grbl::GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.poll().unwrap();
        *ctx.session.lock().unwrap() =
            Some(crate::runtime::MachineSessionHandle::Grbl(session.into()));
        let report = || {
            preview_feedback_report(&ctx, aliencell_test_input())
                .unwrap()
                .machine
        };
        let pending = report();
        assert!(!pending.connected);
        assert!(pending.firmware_version.is_none());
        assert!(pending.handshake_message.is_none());
        if let Some(crate::runtime::MachineSessionHandle::Grbl(session)) =
            ctx.session.lock().unwrap().as_mut()
        {
            session.mark_ready().unwrap();
        }
        let machine = report();
        assert_eq!(machine.firmware_version.as_deref(), Some("1.1h"));
        assert!(
            machine
                .handshake_message
                .unwrap()
                .contains("$30=1000 $32=1")
        );
        assert!(machine.port_name.is_none());
    }

    #[test]
    fn connected_serial_diagnostics_use_connection_event_baud_rate_without_active_profile() {
        let ctx = ServiceContext::with_settings(beambench_core::AppSettings::default());
        let mut transport = beambench_serial::MockSerialTransport::new("COM3");
        transport.enqueue_response("Grbl 1.1h ['$' for help]");
        let mut session = beambench_grbl::GrblSession::new(Box::new(transport));
        session.connect().unwrap();
        session.poll().unwrap();
        session.mark_ready().unwrap();
        *ctx.session.lock().unwrap() =
            Some(crate::runtime::MachineSessionHandle::Grbl(session.into()));
        ctx.push_connection_event(
            "connected",
            Some("COM3".to_owned()),
            Some(115_200),
            Some("Controller handshake succeeded".to_owned()),
            None,
        );

        let snapshot = get_connection_diagnostics(&ctx).unwrap();
        assert!(snapshot.machine.connected);
        assert_eq!(snapshot.machine.port_name.as_deref(), Some("COM3"));
        assert_eq!(snapshot.machine.baud_rate, Some(115_200));
    }
}
