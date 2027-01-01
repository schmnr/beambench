//! Service-layer runtime session and job controller for xTool V2 machines
//! (F1, F1 Ultra, F2 Ultra, F2 Ultra UV, P2, P2S, P3, X1) over TLS-WebSocket port 28900.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use beambench_common::controller_choice::{
    ControllerDriverId, ExplicitControllerSelection, PositiveControllerIdentity,
};
use beambench_common::machine::{
    ControllerEvidenceState, ControllerFamily, ControllerModel, ControllerProductTier,
    DeviceCapabilities, JobProgress, JobState, MachineRunState, MachineStatus, SessionState,
};
use beambench_core::galvo::{GalvoProfileSettings, GalvoSource, GalvoSourceKind};
use beambench_core::{Layer, MachineProfile, XToolV2StoredCredentials};
use beambench_planner::{ExecutionPlan, PlanSegment};
use beambench_xtool::v2::{
    F2_ULTRA_DEFAULT_BED_Z_MM, V2_PORT, V2CameraKind, V2CameraSnapshot, V2Client, V2DeviceEvent,
    V2DeviceState, V2Dialect, V2Error, V2FrameTarget, V2GsCameraGrid, V2MachineInfo,
    V2MeasureRequest, V2MeasureResult, V2P2sGrid, V2PairedCredentials, V2ProcessAction,
    V2UploadTarget, V2WorkMode, X1_BED_BELOW_FOCUS, generate_task_id, md5_hex, turn_half,
    warp_gs_field, warp_p2s_overview,
};
use beambench_xtool::{
    X1Focus, XToolV2CompileConfig, XToolV2CompiledJob, XToolV2JobFormat, XToolV2LaserSource,
    XToolV2LayerSettings, XToolV2Model, compile_v2_frame, compile_v2_job, v2_x1_zip,
};

/// Default TLS-WebSocket port for xTool V2 controllers.
pub const XTOOL_V2_DEFAULT_PORT: u16 = V2_PORT;

/// Stable backend error tag emitted when an xTool V2 controller requires physical button pairing.
pub const XTOOL_V2_PAIRING_REQUIRED_TAG: &str = "[xtool_v2_pairing_required]";

/// Default physical button-press pairing timeout.
pub const XTOOL_V2_PAIRING_TIMEOUT: Duration = Duration::from_secs(60);

/// How long status/event polling errors are tolerated before marking a running job failed.
const XTOOL_V2_POLL_FAILURE_GRACE: Duration = Duration::from_secs(20);

/// Periodic status poll interval while a job or frame is active.
const XTOOL_V2_STATUS_POLL_INTERVAL: Duration = Duration::from_secs(2);

/// Stable string key for an [`XToolV2Model`].
pub const fn v2_model_key(model: XToolV2Model) -> &'static str {
    match model {
        XToolV2Model::F1 => "f1",
        XToolV2Model::F1Ultra => "f1_ultra",
        XToolV2Model::F2Ultra => "f2_ultra",
        XToolV2Model::F2UltraUv => "f2_ultra_uv",
        XToolV2Model::P2 => "p2",
        XToolV2Model::P2S => "p2s",
        XToolV2Model::P3 => "p3",
        XToolV2Model::X1 => "x1",
    }
}

/// Human-readable display name for an [`XToolV2Model`].
pub const fn v2_model_display_name(model: XToolV2Model) -> &'static str {
    match model {
        XToolV2Model::F1 => "xTool F1",
        XToolV2Model::F1Ultra => "xTool F1 Ultra",
        XToolV2Model::F2Ultra => "xTool F2 Ultra",
        XToolV2Model::F2UltraUv => "xTool F2 Ultra UV",
        XToolV2Model::P2 => "xTool P2",
        XToolV2Model::P2S => "xTool P2S",
        XToolV2Model::P3 => "xTool P3",
        XToolV2Model::X1 => "xTool X1",
    }
}

/// Parse an xTool V2 model from a profile key, preset ID, device model name, or machine code.
pub fn parse_v2_model(raw: &str) -> Option<XToolV2Model> {
    let normalized = raw.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return None;
    }
    let compact: String = normalized
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    if compact.contains("f2ultrauv") || compact.contains("gs009") {
        return Some(XToolV2Model::F2UltraUv);
    }
    if compact.contains("f2ultra") || compact.contains("gs008") {
        return Some(XToolV2Model::F2Ultra);
    }
    if compact.contains("f1ultra") {
        return Some(XToolV2Model::F1Ultra);
    }
    if compact == "f1" || compact == "xtoolf1" || compact == "xtoolv2f1" {
        return Some(XToolV2Model::F1);
    }
    if compact.contains("p2s") || compact.contains("zy013") {
        return Some(XToolV2Model::P2S);
    }
    if compact == "p2" || compact == "xtoolp2" || compact == "xtoolv2p2" {
        return Some(XToolV2Model::P2);
    }
    if compact == "p3"
        || compact == "xtoolp3"
        || compact == "xtoolv2p3"
        || compact.starts_with("p30")
    {
        return Some(XToolV2Model::P3);
    }
    if compact == "x1"
        || compact == "xtoolx1"
        || compact == "xtoolv2x1"
        || compact.contains("js001")
    {
        return Some(XToolV2Model::X1);
    }
    None
}

/// Never let an unknown reply or a stale profile choose the command family.
fn infer_v2_model(info: &V2MachineInfo, hint: Option<&str>) -> Result<XToolV2Model, String> {
    let name = info.device_model.as_deref().and_then(parse_v2_model);
    let code = info.machine_code.as_deref().and_then(parse_v2_model);
    let model = name
        .or(code)
        .ok_or("Unrecognized xTool machine. Check the connection and reconnect.")?;
    if (info.dialect == V2Dialect::X1) != (model == XToolV2Model::X1)
        || code.is_some_and(|id| id != model)
        || hint
            .and_then(parse_v2_model)
            .is_some_and(|expected| expected != model)
    {
        return Err(
            "The connected xTool does not match the selected machine. Check your profile.".into(),
        );
    }
    Ok(model)
}

#[test]
fn model_must_agree_with_dialect_code_and_selected_profile() {
    let mut info = V2MachineInfo {
        host: String::new(),
        port: 0,
        dialect: V2Dialect::Gs,
        device_model: Some("F2 Ultra UV".into()),
        device_sn: None,
        firmware_version: None,
        machine_code: Some("GS009-4".into()),
        paired: true,
        initial_state: Default::default(),
        raw_machine_info: None,
    };
    assert_eq!(
        infer_v2_model(&info, None).unwrap(),
        XToolV2Model::F2UltraUv
    );
    assert!(infer_v2_model(&info, Some("X1")).is_err());
    info.device_model = Some("F1".into());
    assert!(infer_v2_model(&info, None).is_err());
    info.device_model = Some("X1".into());
    info.machine_code = None;
    assert!(infer_v2_model(&info, None).is_err());
    info.dialect = V2Dialect::X1;
    assert_eq!(infer_v2_model(&info, None).unwrap(), XToolV2Model::X1);
    info.device_model = None;
    assert!(infer_v2_model(&info, Some("X1")).is_err());
}

/// Convert profile-stored credentials into transport credentials.
pub fn to_transport_credentials(creds: &XToolV2StoredCredentials) -> V2PairedCredentials {
    V2PairedCredentials {
        client_id: creds.client_id.clone(),
        token: creds.token.clone(),
        device_sn: creds.device_sn.clone(),
        device_model: creds.device_model.clone(),
    }
}

/// Convert transport pairing credentials into profile-stored credentials.
pub fn to_stored_credentials(creds: &V2PairedCredentials) -> XToolV2StoredCredentials {
    XToolV2StoredCredentials {
        client_id: creds.client_id.clone(),
        token: creds.token.clone(),
        device_sn: creds.device_sn.clone(),
        device_model: creds.device_model.clone(),
    }
}

/// Standard MOPA pulse widths (ns) offered on xTool F2 Ultra (`200` ns default first).
const XTOOL_V2_F2_ULTRA_MOPA_PULSE_WIDTHS_NS: &[u32] = &[
    200, 1, 2, 4, 6, 9, 13, 20, 30, 45, 55, 60, 80, 100, 150, 250, 300, 350, 500,
];

/// Build the default [`GalvoProfileSettings`] for an xTool V2 galvo model, or `None` for gantry
/// models (`P2`, `P2S`, `P3`, `X1`).
///
/// The first source in `sources` matches [`XToolV2LayerSettings::default_for_model`] so layers
/// without an explicit `source_id` select the model's expected default source.
pub fn default_v2_galvo_profile(model: XToolV2Model) -> Option<GalvoProfileSettings> {
    if !model.is_galvo() {
        return None;
    }
    let (field_width_mm, field_height_mm) = model.default_bed_mm();
    let diode_source = GalvoSource {
        id: "diode".to_string(),
        name: "Blue diode".to_string(),
        kind: GalvoSourceKind::Diode,
        max_power_percent: 100.0,
        frequency_khz_min: 1.0,
        frequency_khz_max: 200.0,
        default_frequency_khz: 40.0,
        pulse_widths_ns: Vec::new(),
        ..GalvoSource::default()
    };
    let sources = match model {
        XToolV2Model::F1 => vec![
            diode_source,
            GalvoSource {
                id: "ir".to_string(),
                name: "Infrared (1064 nm)".to_string(),
                kind: GalvoSourceKind::Fiber,
                max_power_percent: 100.0,
                frequency_khz_min: 1.0,
                frequency_khz_max: 200.0,
                default_frequency_khz: 40.0,
                pulse_widths_ns: Vec::new(),
                ..GalvoSource::default()
            },
        ],
        XToolV2Model::F1Ultra => vec![
            GalvoSource {
                id: "fiber".to_string(),
                name: "Fiber (1064 nm)".to_string(),
                kind: GalvoSourceKind::Fiber,
                max_power_percent: 100.0,
                frequency_khz_min: 1.0,
                frequency_khz_max: 200.0,
                default_frequency_khz: 65.0,
                pulse_widths_ns: Vec::new(),
                ..GalvoSource::default()
            },
            diode_source,
        ],
        XToolV2Model::F2Ultra => vec![
            GalvoSource {
                id: "fiber".to_string(),
                name: "MOPA fiber (red)".to_string(),
                kind: GalvoSourceKind::Fiber,
                max_power_percent: 100.0,
                frequency_khz_min: 1.0,
                frequency_khz_max: 4000.0,
                default_frequency_khz: 65.0,
                pulse_widths_ns: XTOOL_V2_F2_ULTRA_MOPA_PULSE_WIDTHS_NS.to_vec(),
                ..GalvoSource::default()
            },
            diode_source,
        ],
        XToolV2Model::F2UltraUv => vec![GalvoSource {
            id: "uv".to_string(),
            name: "UV".to_string(),
            kind: GalvoSourceKind::Uv,
            max_power_percent: 100.0,
            frequency_khz_min: 1.0,
            frequency_khz_max: 300.0,
            default_frequency_khz: 40.0,
            pulse_widths_ns: Vec::new(),
            ..GalvoSource::default()
        }],
        XToolV2Model::P2 | XToolV2Model::P2S | XToolV2Model::P3 | XToolV2Model::X1 => return None,
    };
    Some(GalvoProfileSettings {
        field_width_mm,
        field_height_mm,
        sources,
        ..GalvoProfileSettings::default()
    })
}

fn resolve_v2_galvo_source_id<'a>(
    source_id: Option<&str>,
    profile: &'a GalvoProfileSettings,
    hardware: &'a GalvoProfileSettings,
) -> Result<(XToolV2LaserSource, &'a GalvoSource, &'a GalvoSource), String> {
    let source = match source_id {
        Some(id) => profile.source(id).map(|(_, s)| s).ok_or_else(|| {
            format!(
                "The selected xTool source '{id}' is unavailable. Choose a source for this machine."
            )
        })?,
        None => profile
            .sources
            .first()
            .ok_or("No xTool laser source configured.")?,
    };
    let Some(device_source) = hardware.sources.iter().find(|s| s.kind == source.kind) else {
        return Err(format!(
            "Source '{}' is incompatible with the selected xTool model.",
            source.id
        ));
    };
    let kind = match source.kind {
        GalvoSourceKind::Diode => XToolV2LaserSource::Diode,
        GalvoSourceKind::Fiber => XToolV2LaserSource::Mopa,
        GalvoSourceKind::Uv => XToolV2LaserSource::Uv,
        GalvoSourceKind::Co2 => return Err("Unsupported xTool galvo source".into()),
    };
    Ok((kind, source, device_source))
}

/// Build an [`XToolV2CompileConfig`] from the active profile, resolved model, and optional layers.
pub fn build_v2_compile_config(
    profile: &MachineProfile,
    model: XToolV2Model,
    material_thickness_mm: f64,
    layers: Option<&[Layer]>,
) -> Result<XToolV2CompileConfig, String> {
    let hardware = default_v2_galvo_profile(model);
    let mut config = XToolV2CompileConfig::for_model(model);
    config.bed_width_mm = profile.bed_width_mm;
    config.bed_height_mm = profile.bed_height_mm;
    config.material_thickness_mm = if material_thickness_mm.is_finite() {
        material_thickness_mm.max(0.0)
    } else {
        0.0
    };
    config.focus_v_mm = profile.xtool_v2_focus_v_mm;
    // Rotary and untested galvo Z-stepping remain fail-closed on xTool V2.
    config.rotary_enabled = profile.rotary_enabled;
    config.allow_rotary = false;
    config.allow_experimental_galvo_z = false;

    if let Some(layers) = layers {
        for layer in layers
            .iter()
            .filter(|layer| layer.enabled && !layer.is_tool_layer)
        {
            for entry in layer.entries.iter().filter(|entry| entry.output_enabled) {
                let mut settings = XToolV2LayerSettings::default_for_model(model);
                if let Some(hardware) = hardware.as_ref() {
                    let entry_galvo = entry.galvo.as_ref();
                    let (laser_source, profile_source, device_source) = resolve_v2_galvo_source_id(
                        entry_galvo.and_then(|g| g.source_id.as_deref()),
                        profile.galvo.as_ref().unwrap_or(hardware),
                        hardware,
                    )?;
                    settings.laser_source = laser_source;
                    let khz = entry_galvo
                        .and_then(|g| g.frequency_khz)
                        .unwrap_or(profile_source.default_frequency_khz);
                    if [profile_source, device_source].iter().any(|source| {
                        !(source.frequency_khz_min..=source.frequency_khz_max).contains(&khz)
                    }) {
                        return Err(format!(
                            "Frequency outside the range for xTool source '{}'.",
                            profile_source.id
                        ));
                    }
                    settings.frequency_khz = khz;
                    if laser_source == XToolV2LaserSource::Mopa
                        && let Some(ns) = entry_galvo
                            .and_then(|g| g.pulse_width_ns)
                            .or_else(|| profile_source.pulse_widths_ns.first().copied())
                    {
                        if f64::from(ns) * khz > 1_000_000.
                            || !profile_source.pulse_widths_ns.contains(&ns)
                            || !device_source.pulse_widths_ns.contains(&ns)
                        {
                            return Err(format!(
                                "Unsupported pulse width for xTool source '{}'.",
                                profile_source.id
                            ));
                        }
                        settings.pulse_width_ns = f64::from(ns);
                    }
                    // Beam Bench's planner already expands per-entry passes and layer global_passes
                    // into ExecutionPlan segments. Keep `.xf` description.json `repeat = 1` (matching
                    // xTool Studio captures) so passes and duration estimates are never double-counted.
                    settings.repeat = 1;
                } else {
                    settings.air_assist = entry.air_assist;
                    settings.air_level_percent = if entry.air_assist { 100.0 } else { 0.0 };
                }
                config
                    .layer_settings
                    .insert(entry.id.to_string(), settings.clone());
                config
                    .layer_settings
                    .entry(layer.id.to_string())
                    .or_insert(settings);
            }
        }
    }
    Ok(config)
}

/// A frame that is checked but not yet built. Some of it depends on what the
/// laser reports at that moment, so it is built each time it is sent
/// ([`XToolV2RuntimeJob::start_frame`]), repeats included.
#[derive(Debug, Clone)]
pub struct XToolV2PreparedFrame {
    plan: ExecutionPlan,
    config: XToolV2CompileConfig,
}

/// Frame trace ready for `V2Client::upload_and_frame`.
#[derive(Debug, Clone)]
pub struct XToolV2CompiledFrame {
    pub target: V2FrameTarget,
    pub payload: Vec<u8>,
    pub is_auto_started: bool,
}

/// Extract a closed frame outline from an execution plan (explicit `Frame` segments or bounds).
fn extract_frame_outline(plan: &ExecutionPlan) -> Result<Vec<(f64, f64)>, String> {
    let mut outline = Vec::new();
    for seg in &plan.segments {
        if let PlanSegment::Frame { path, .. } = seg {
            for pt in path {
                outline.push((pt.x, pt.y));
            }
        }
    }
    if outline.len() >= 2 {
        return Ok(outline);
    }
    let min = plan.bounds.min;
    let max = plan.bounds.max;
    if !min.x.is_finite() || !min.y.is_finite() || !max.x.is_finite() || !max.y.is_finite() {
        return Err("Execution plan has no valid bounds to frame on xTool V2".to_string());
    }
    if (max.x - min.x).abs() < 1e-6 && (max.y - min.y).abs() < 1e-6 {
        return Err("Execution plan bounds are empty".to_string());
    }
    Ok(vec![
        (min.x, min.y),
        (max.x, min.y),
        (max.x, max.y),
        (min.x, max.y),
        (min.x, min.y),
    ])
}

/// Compile a Beam Bench execution plan into the target xTool V2 job payload.
pub fn compile_v2_job_for_profile(
    plan: &ExecutionPlan,
    profile: &MachineProfile,
    model: XToolV2Model,
    material_thickness_mm: f64,
    layers: Option<&[Layer]>,
) -> Result<(XToolV2CompiledJob, bool), String> {
    if let Some(layers) = layers {
        crate::ops::output::require_planar_output(plan, layers, "xTool V2")?;
    }
    let config = build_v2_compile_config(profile, model, material_thickness_mm, layers)?;
    let compiled = compile_v2_job(plan, &config)
        .map_err(|error| format!("xTool V2 job compile failed: {error}"))?;
    let is_engraving = plan
        .segments
        .iter()
        .any(|segment| matches!(segment, PlanSegment::Raster { .. }));
    Ok((compiled, is_engraving))
}

pub(crate) enum PreparedV2Upload {
    Memory(XToolV2CompiledJob),
    Galvo {
        model: XToolV2Model,
        file: std::fs::File,
        seconds: f64,
        len: usize,
    },
}

impl PreparedV2Upload {
    pub(crate) fn estimated_secs(&self) -> f64 {
        match self {
            Self::Memory(job) => job.estimated_secs,
            Self::Galvo { seconds, .. } => *seconds,
        }
    }
}

pub(crate) fn prepare_v2_upload(
    plan: &ExecutionPlan,
    profile: &MachineProfile,
    model: XToolV2Model,
    material_thickness_mm: f64,
    layers: Option<&[Layer]>,
    cancelled: impl Fn() -> bool,
) -> Result<(PreparedV2Upload, bool), String> {
    if cancelled() {
        return Err("Job cancelled".into());
    }
    if !model.is_galvo() {
        let (job, engraving) =
            compile_v2_job_for_profile(plan, profile, model, material_thickness_mm, layers)?;
        if cancelled() {
            return Err("Job cancelled".into());
        }
        return Ok((PreparedV2Upload::Memory(job), engraving));
    }
    if let Some(layers) = layers {
        crate::ops::output::require_planar_output(plan, layers, "xTool V2")?;
    }
    let config = build_v2_compile_config(profile, model, material_thickness_mm, layers)?;
    let io_error = |e| format!("Cannot stage xTool job in temporary storage: {e}");
    // Anonymous scratch storage is released on drop, including process termination.
    // Prefer local cache storage on Linux, where /tmp is often a RAM disk.
    let mut file = dirs::cache_dir()
        .filter(|p| p.is_dir())
        .map_or_else(tempfile::tempfile, tempfile::tempfile_in)
        .map_err(io_error)?;
    let seconds =
        beambench_xtool::v2_galvo_xf::stage_galvo_xf(plan, &config, &mut file, &cancelled)
            .map_err(|error| format!("xTool V2 job compile failed: {error}"))?;
    let len = usize::try_from(file.metadata().map_err(io_error)?.len())
        .map_err(|_| "XF job too large")?;
    if cancelled() {
        return Err("Job cancelled".into());
    }
    let engraving = plan
        .segments
        .iter()
        .any(|s| matches!(s, PlanSegment::Raster { .. }));
    Ok((
        PreparedV2Upload::Galvo {
            model,
            file,
            seconds,
            len,
        },
        engraving,
    ))
}

/// Error message returned when framing is requested on xTool P2 / P2S.
///
/// Framing protocol exchanges were recorded on xTool P3 only; P2 / P2S use plain job upload
/// without a lifting table and have no recorded frame sequence.
pub const XTOOL_V2_P2_NO_FRAME_MESSAGE: &str = "Framing is not supported on xTool P2 / P2S yet (framing is only recorded for xTool P3). Use the overview camera to check placement.";

pub(crate) const fn v2_frame_blocker(model: XToolV2Model) -> Option<&'static str> {
    if model.is_uv() {
        Some(crate::ops::galvo_io::UV_FRAME_DISABLED)
    } else if model.is_p2_style() {
        Some(XTOOL_V2_P2_NO_FRAME_MESSAGE)
    } else {
        None
    }
}

pub const fn v2_model_can_frame(model: XToolV2Model) -> bool {
    v2_frame_blocker(model).is_none()
}

/// Whether this xTool V2 model's built-in field camera photo should be rotated 180°.
///
/// Based on a single F1 Ultra owner's report (PiLight#104); not yet confirmed on physical hardware.
pub const fn v2_model_turns_camera_180(model: XToolV2Model) -> bool {
    matches!(model, XToolV2Model::F1 | XToolV2Model::F1Ultra)
}

/// Default bare-bed autofocus lift reference (mm) for GS center-autofocus models when the profile
/// does not specify `xtool_v2_focus_v_mm`.
///
/// Uses PiLight's measured F2 Ultra bare-bed lift (`7.62 mm`) for `F2Ultra`; other GS models have
/// no recorded bare-bed measurement yet and default to `0.0 mm`.
pub const fn default_gs_bed_z_mm(model: XToolV2Model) -> f64 {
    match model {
        XToolV2Model::F2Ultra => F2_ULTRA_DEFAULT_BED_Z_MM,
        _ => 0.0,
    }
}

/// Result of capturing a built-in xTool V2 camera frame, including whether factory grid
/// straightening and/or 180° orientation correction were applied.
#[derive(Debug, Clone)]
pub struct XToolV2CameraCaptureOutcome {
    pub snapshot: V2CameraSnapshot,
    pub straightened: bool,
    pub turned_180: bool,
    pub fallback_reason: Option<String>,
}

/// Check that a Beam Bench execution plan can be framed on this xTool V2 model.
pub fn prepare_v2_frame_for_profile(
    plan: &ExecutionPlan,
    profile: &MachineProfile,
    model: XToolV2Model,
    material_thickness_mm: f64,
) -> Result<XToolV2PreparedFrame, String> {
    if let Some(reason) = v2_frame_blocker(model) {
        return Err(reason.to_string());
    }
    let config = build_v2_compile_config(profile, model, material_thickness_mm, None)?;
    compile_v2_frame_trace(plan, &config)?;
    Ok(XToolV2PreparedFrame {
        plan: plan.clone(),
        config,
    })
}

fn compile_v2_frame_trace(
    plan: &ExecutionPlan,
    config: &XToolV2CompileConfig,
) -> Result<XToolV2CompiledFrame, String> {
    match config.model.job_format() {
        XToolV2JobFormat::X1Zip => {
            let outline = extract_frame_outline(plan)?;
            let focus = X1Focus::from_config(config);
            let payload = v2_x1_zip::build_x1_frame_zip(&outline, config, focus)
                .map_err(|error| format!("xTool X1 frame compile failed: {error}"))?;
            Ok(XToolV2CompiledFrame {
                target: V2FrameTarget::X1Zip {
                    workhead: "CO2".to_string(),
                },
                payload,
                is_auto_started: false,
            })
        }
        XToolV2JobFormat::PSeriesBgcode => {
            let gcode = compile_v2_frame(plan, config)
                .map_err(|error| format!("xTool V2 frame compile failed: {error}"))?;
            Ok(XToolV2CompiledFrame {
                target: V2FrameTarget::P3Gcode,
                payload: gcode.into_bytes(),
                is_auto_started: false,
            })
        }
        XToolV2JobFormat::XfTar => {
            let gcode = compile_v2_frame(plan, config)
                .map_err(|error| format!("xTool V2 frame compile failed: {error}"))?;
            Ok(XToolV2CompiledFrame {
                target: V2FrameTarget::GsGcode,
                payload: gcode.into_bytes(),
                is_auto_started: true,
            })
        }
    }
}

/// Resolve the material thickness (mm) required to compile a job or frame for `model`.
///
/// On `P3` and `X1`, motorized focus depends directly on material thickness, so an unset
/// (`None`) project material height is refused instead of silently defaulting to `0.0 mm`.
/// Explicit `Some(0.0)` is allowed (for flat paper/bare bed or a `0.0 mm` Measure result).
pub fn resolve_v2_material_thickness_mm(
    model: XToolV2Model,
    material_height_mm: Option<f64>,
) -> Result<f64, String> {
    match (model, material_height_mm) {
        (XToolV2Model::P3 | XToolV2Model::X1, None) => Err(
            "Material thickness is not set. Enter a material thickness or run Measure before starting a job on xTool P3 or X1."
                .to_string(),
        ),
        (XToolV2Model::P3 | XToolV2Model::X1, Some(h)) if !h.is_finite() => Err(
            "Material thickness must be a finite number before starting a job on xTool P3 or X1."
                .to_string(),
        ),
        (_, Some(h)) if h.is_finite() => Ok(h),
        (_, _) => Ok(0.0),
    }
}

/// Stable camera kind key for camera alignment scoping (`lid` / `head` / `overview` / `field`).
pub const fn v2_camera_kind_key(kind: V2CameraKind) -> &'static str {
    match kind {
        V2CameraKind::X1Lid { .. } | V2CameraKind::P3Lid { .. } => "lid",
        V2CameraKind::X1Head { .. } => "head",
        V2CameraKind::P2sOverview => "overview",
        V2CameraKind::GsField { .. } => "field",
    }
}

/// Build a unique, stable camera alignment ID scoped to both this xTool V2 device
/// (`model`, `host:port`, and device SN when available) and the camera kind
/// (`lid` / `head` / `overview` / `field`).
pub fn v2_camera_id(
    model: XToolV2Model,
    host: &str,
    port: u16,
    device_sn: Option<&str>,
    kind: V2CameraKind,
) -> String {
    let host_key = host.trim().to_ascii_lowercase();
    let sn_suffix = device_sn
        .map(str::trim)
        .filter(|sn| !sn.is_empty())
        .map(|sn| format!(":{sn}"))
        .unwrap_or_default();
    format!(
        "xtool-v2:{}:{host_key}:{port}{sn_suffix}:{}",
        v2_model_key(model),
        v2_camera_kind_key(kind),
    )
}

/// Pick the default built-in camera for an xTool V2 model.
pub fn default_camera_kind(model: XToolV2Model, material_thickness_mm: f64) -> V2CameraKind {
    match model {
        XToolV2Model::X1 => V2CameraKind::x1_lid(),
        XToolV2Model::P3 => V2CameraKind::P3Lid {
            thickness_mm: material_thickness_mm.max(0.0),
        },
        XToolV2Model::P2 | XToolV2Model::P2S => V2CameraKind::P2sOverview,
        XToolV2Model::F1
        | XToolV2Model::F1Ultra
        | XToolV2Model::F2Ultra
        | XToolV2Model::F2UltraUv => V2CameraKind::gs_field(),
    }
}

fn format_v2_connect_error(error: V2Error) -> String {
    match error {
        V2Error::PairingRequired { message } => {
            format!("{XTOOL_V2_PAIRING_REQUIRED_TAG} {message}")
        }
        other => other.to_string(),
    }
}

/// Live service-layer session wrapping [`V2Client`].
pub struct XToolV2RuntimeSession {
    client: V2Client,
    host: String,
    port: u16,
    info: V2MachineInfo,
    model: XToolV2Model,
    machine_status: MachineStatus,
    state: V2DeviceState,
    active_output: bool,
    disconnected: bool,
    p2s_grid: Option<V2P2sGrid>,
    gs_grid: Option<V2GsCameraGrid>,
}

impl XToolV2RuntimeSession {
    /// Connect to an xTool V2 controller over TLS-WebSocket port 28900.
    ///
    /// Returns a `[xtool_v2_pairing_required]` tagged error if the controller
    /// requires a physical button-press pairing sequence.
    pub fn connect(
        host: &str,
        port: u16,
        model_hint: Option<&str>,
        credentials: Option<&V2PairedCredentials>,
    ) -> Result<Self, String> {
        let host = host.trim();
        if host.is_empty() {
            return Err("xTool V2 host cannot be empty".to_string());
        }
        let (client, info) = V2Client::connect_and_identify(host, port, credentials)
            .map_err(format_v2_connect_error)?;
        Self::from_connected(client, info, host, port, model_hint)
    }

    /// Perform physical button-press pairing and return the connected live session
    /// alongside the newly issued credentials to persist on the machine profile.
    pub fn pair(
        host: &str,
        port: u16,
        model_hint: Option<&str>,
        timeout: Duration,
        cancel_flag: &AtomicBool,
    ) -> Result<(Self, V2PairedCredentials), String> {
        let host = host.trim();
        if host.is_empty() {
            return Err("xTool V2 host cannot be empty".to_string());
        }
        let (client, creds, info) = V2Client::request_pairing(host, port, timeout, cancel_flag)
            .map_err(|error| error.to_string())?;
        let session = Self::from_connected(client, info, host, port, model_hint)?;
        Ok((session, creds))
    }

    fn from_connected(
        client: V2Client,
        info: V2MachineInfo,
        host: &str,
        port: u16,
        model_hint: Option<&str>,
    ) -> Result<Self, String> {
        let model = infer_v2_model(&info, model_hint)?;
        let state = info.initial_state.clone();
        let active_output = !state.is_idle();
        let mut session = Self {
            client,
            host: host.to_string(),
            port,
            info,
            model,
            machine_status: MachineStatus::default(),
            state,
            active_output,
            disconnected: false,
            p2s_grid: None,
            gs_grid: None,
        };
        session.refresh_machine_status();
        Ok(session)
    }

    pub const fn driver(&self) -> ControllerDriverId {
        ControllerDriverId::XToolV2
    }

    pub const fn controller_model(&self) -> ControllerModel {
        ControllerModel::XToolV2
    }

    pub const fn product_tier(&self) -> ControllerProductTier {
        ControllerProductTier::Beta
    }

    pub const fn evidence_state(&self) -> ControllerEvidenceState {
        ControllerEvidenceState::Emulated
    }

    pub const fn model(&self) -> XToolV2Model {
        self.model
    }

    pub fn machine_info(&self) -> &V2MachineInfo {
        &self.info
    }

    pub fn endpoint(&self) -> (String, u16) {
        (self.host.clone(), self.port)
    }

    pub fn endpoint_name(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }

    /// Return a cloneable handle to the underlying client's cooperative emergency-stop flag.
    pub fn stop_flag(&self) -> Arc<AtomicBool> {
        self.client.stop_flag()
    }

    /// Clear any pending cooperative stop request on the underlying client.
    pub fn reset_stop_requested(&self) {
        self.client.reset_stop_requested();
    }

    /// Derive a unique camera alignment identifier scoped to this device AND camera kind.
    pub fn camera_id_for_kind(&self, kind: V2CameraKind) -> String {
        v2_camera_id(
            self.model,
            &self.host,
            self.port,
            self.info.device_sn.as_deref(),
            kind,
        )
    }

    pub fn capabilities(&self) -> DeviceCapabilities {
        DeviceCapabilities {
            can_pause_resume: true,
            can_frame: v2_model_can_frame(self.model),
            can_run_job: true,
            supports_rotary: false,
            supports_cylinder: false,
            supports_camera_alignment: true,
            ..DeviceCapabilities::disabled()
        }
    }

    pub fn selection(&self) -> ExplicitControllerSelection {
        ExplicitControllerSelection::KnownDriver {
            driver: ControllerDriverId::XToolV2,
        }
    }

    pub fn detected_identity(&self) -> PositiveControllerIdentity {
        let family = if self.model.is_galvo() {
            ControllerFamily::Galvo
        } else {
            ControllerFamily::Gcode
        };
        PositiveControllerIdentity {
            family,
            model: ControllerModel::XToolV2,
            firmware_identity: self
                .info
                .device_model
                .clone()
                .or_else(|| Some(v2_model_display_name(self.model).to_string())),
            firmware_version: self.info.firmware_version.clone(),
            evidence: vec![format!(
                "xTool V2 TLS-WebSocket identity confirmed ({}, dialect {:?})",
                v2_model_display_name(self.model),
                self.info.dialect
            )],
        }
    }

    pub fn session_state(&self) -> SessionState {
        if self.disconnected {
            return SessionState::Disconnected;
        }
        match self.state.mode {
            V2WorkMode::Idle | V2WorkMode::WorkDone | V2WorkMode::WorkReady => SessionState::Ready,
            V2WorkMode::WorkPlay => SessionState::Running,
            V2WorkMode::WorkPause => SessionState::Paused,
            V2WorkMode::Unknown => SessionState::Error,
        }
    }

    pub fn controller_info(&self) -> HashMap<String, String> {
        let mut info = HashMap::new();
        info.insert(
            "transport".to_string(),
            "xTool V2 TLS-WebSocket".to_string(),
        );
        info.insert("host".to_string(), self.host.clone());
        info.insert("port".to_string(), self.port.to_string());
        info.insert(
            "model".to_string(),
            v2_model_display_name(self.model).to_string(),
        );
        info.insert(
            "dialect".to_string(),
            match self.info.dialect {
                V2Dialect::X1 => "x1",
                V2Dialect::Gs => "gs",
            }
            .to_string(),
        );
        if let Some(value) = &self.info.device_model {
            info.insert("device_model".to_string(), value.clone());
        }
        if let Some(value) = &self.info.device_sn {
            info.insert("serial_number".to_string(), value.clone());
        }
        if let Some(value) = &self.info.firmware_version {
            info.insert("firmware_version".to_string(), value.clone());
        }
        if let Some(value) = &self.info.machine_code {
            info.insert("machine_code".to_string(), value.clone());
        }
        info
    }

    pub fn machine_status(&self) -> &MachineStatus {
        &self.machine_status
    }

    pub fn set_camera_settle_delay(&mut self, delay: Duration) {
        self.client.set_camera_settle_delay(delay);
    }

    /// Upload a compiled job payload and arm it for the machine's physical start button.
    pub fn upload_job(
        &mut self,
        compiled: &XToolV2CompiledJob,
        is_engraving: bool,
    ) -> Result<V2DeviceState, String> {
        self.upload_reader(
            &mut std::io::Cursor::new(compiled.bytes.as_slice()),
            compiled.estimated_secs,
            is_engraving,
        )
    }

    fn upload_reader(
        &mut self,
        input: &mut (impl std::io::Read + std::io::Seek),
        estimated_secs: f64,
        is_engraving: bool,
    ) -> Result<V2DeviceState, String> {
        self.require_known_mode()?;
        let task_id = generate_task_id(self.model.default_watts());
        let target = match self.model {
            XToolV2Model::X1 => V2UploadTarget::X1Zip {
                task_id,
                is_engraving,
                workhead: "CO2".to_string(),
                lens_type: 1,
            },
            XToolV2Model::P3 => V2UploadTarget::P3Bgcode {
                task_id,
                estimated_secs: estimated_secs.ceil().max(1.0) as u64,
            },
            XToolV2Model::P2 | XToolV2Model::P2S => V2UploadTarget::P2sBgcode {
                task_id,
                check_lid_closed: true,
            },
            XToolV2Model::F1
            | XToolV2Model::F1Ultra
            | XToolV2Model::F2Ultra
            | XToolV2Model::F2UltraUv => V2UploadTarget::GsXf { task_id },
        };
        let state = self
            .client
            .upload_and_prepare_job_from_reader(&target, input)
            .map_err(|error| self.upload_failed(error))?;
        self.state = state.clone();
        self.active_output = true;
        self.refresh_machine_status();
        Ok(state)
    }

    /// Remember a job or frame that may still be on the machine after an upload
    /// failed, so Cancel and Disconnect stop it.
    fn upload_failed(&mut self, error: V2Error) -> String {
        if matches!(error, V2Error::StopNotConfirmed { .. }) {
            self.active_output = true;
            self.state = self.client.last_state().clone();
            self.refresh_machine_status();
            return format!(
                "[emergency_stop_unconfirmed] The upload was interrupted and Beam Bench could not confirm the machine stopped: {error}. Use the machine's physical emergency stop or disconnect laser power now."
            );
        }
        error.to_string()
    }

    /// Whether the machine may have an armed or running job.
    pub fn has_active_output(&self) -> bool {
        self.active_output
    }

    /// Upload and arm/start a frame trace on the xTool V2 controller.
    pub fn upload_frame(&mut self, frame: &XToolV2CompiledFrame) -> Result<V2DeviceState, String> {
        self.require_known_mode()?;
        if let Some(reason) = v2_frame_blocker(self.model) {
            return Err(reason.to_string());
        }
        let state = self
            .client
            .upload_and_frame(&frame.target, &frame.payload)
            .map_err(|error| self.upload_failed(error))?;
        self.state = state.clone();
        self.active_output = true;
        self.refresh_machine_status();
        Ok(state)
    }

    /// Compile and upload a job directly from a plan and machine profile.
    pub fn start_job(
        &mut self,
        plan: &ExecutionPlan,
        profile: &MachineProfile,
        material_thickness_mm: f64,
        layers: Option<&[Layer]>,
    ) -> Result<XToolV2RuntimeJob, String> {
        let (compiled, is_engraving) = prepare_v2_upload(
            plan,
            profile,
            self.model,
            material_thickness_mm,
            layers,
            || false,
        )?;
        let seconds = compiled.estimated_secs();
        let mut compiled = compiled;
        XToolV2RuntimeJob::start_prepared(&mut compiled, is_engraving, self, Some(seconds))
    }

    /// Compile and upload a frame trace directly from a plan and machine profile.
    pub fn frame_job(
        &mut self,
        plan: &ExecutionPlan,
        profile: &MachineProfile,
        material_thickness_mm: f64,
    ) -> Result<XToolV2RuntimeJob, String> {
        let prepared =
            prepare_v2_frame_for_profile(plan, profile, self.model, material_thickness_mm)?;
        XToolV2RuntimeJob::start_frame(&prepared, self)
    }

    /// Build a frame from what the laser reports now. If it does not answer,
    /// nothing is sent: a guess would frame in the wrong place or move the bed.
    fn compile_frame(
        &mut self,
        prepared: &XToolV2PreparedFrame,
    ) -> Result<XToolV2CompiledFrame, String> {
        self.require_known_mode()?;
        let mut config = prepared.config.clone();
        match self.model {
            // The X1 frames with a red dot that sits beside the beam.
            XToolV2Model::X1 => {
                config.x1_dot_offset_mm = self
                    .client
                    .x1_red_dot_offset()
                    .map_err(|error| error.to_string())?;
            }
            // A wrong material height must not lift the material into the head.
            XToolV2Model::P3 => {
                let (_, _, bed_v) = self.client.p3_coord().map_err(|error| error.to_string())?;
                config.p3_frame_bed_v_mm = Some(bed_v);
            }
            _ => {}
        }
        compile_v2_frame_trace(&prepared.plan, &config)
    }

    /// Run material distance measurement / autofocus for this xTool V2 model.
    pub fn measure(
        &mut self,
        profile: &MachineProfile,
        x_mm: Option<f64>,
        y_mm: Option<f64>,
    ) -> Result<V2MeasureResult, String> {
        self.require_known_mode()?;
        let cx = x_mm
            .filter(|v| v.is_finite())
            .unwrap_or(profile.bed_width_mm * 0.5);
        let cy = y_mm
            .filter(|v| v.is_finite())
            .unwrap_or(profile.bed_height_mm * 0.5);
        let request = match self.model {
            XToolV2Model::P2 | XToolV2Model::P2S => {
                return Err("Distance measurement is unavailable on xTool P2 / P2S.".into());
            }
            XToolV2Model::P3 => V2MeasureRequest::P3BedLift {
                x_mm: cx,
                y_mm: cy,
                bed_width_mm: profile.bed_width_mm,
            },
            XToolV2Model::X1 => V2MeasureRequest::X1RedDot {
                x_mm: cx,
                y_mm: cy,
                bed_width_mm: profile.bed_width_mm,
                bed_height_mm: profile.bed_height_mm,
                bed_focus_v_mm: profile.xtool_v2_focus_v_mm,
                bed_below_focus_mm: X1_BED_BELOW_FOCUS,
            },
            XToolV2Model::F1
            | XToolV2Model::F1Ultra
            | XToolV2Model::F2Ultra
            | XToolV2Model::F2UltraUv => V2MeasureRequest::GsCenterAutofocus {
                bed_z_mm: profile
                    .xtool_v2_focus_v_mm
                    .unwrap_or_else(|| default_gs_bed_z_mm(self.model)),
            },
        };
        self.client
            .measure_distance(request)
            .map_err(|error| error.to_string())
    }

    /// Capture a JPEG snapshot from the built-in camera over `file_stream`, straightening P2 / P2S
    /// overview and GS field photos with their factory calibration grid when available (and turning
    /// F1 / F1 Ultra photos 180°). Fails soft to the raw JPEG if the grid is missing or invalid.
    pub fn capture_camera_with_outcome(
        &mut self,
        kind: Option<V2CameraKind>,
        material_thickness_mm: f64,
    ) -> Result<XToolV2CameraCaptureOutcome, String> {
        let target = kind.unwrap_or_else(|| default_camera_kind(self.model, material_thickness_mm));
        let mut snapshot = self
            .client
            .capture_camera(target)
            .map_err(|error| error.to_string())?;

        let mut straightened = false;
        let mut turned_180 = false;
        let mut fallback_reason = None;

        match target {
            V2CameraKind::P2sOverview => {
                let grid_res = match self.p2s_grid.take() {
                    Some(g) => Ok(g),
                    None => self.client.p2s_camera_grid(),
                };
                match grid_res {
                    Ok(grid) => match warp_p2s_overview(&snapshot.jpeg_bytes, &grid) {
                        Ok(warped) => {
                            self.p2s_grid = Some(grid);
                            snapshot.md5_hex = md5_hex(&warped);
                            snapshot.jpeg_bytes = warped;
                            straightened = true;
                        }
                        Err(error) => {
                            fallback_reason = Some(format!(
                                "P2/P2S camera grid warp failed; storing raw photo: {error}"
                            ));
                        }
                    },
                    Err(error) => {
                        fallback_reason = Some(format!(
                            "P2/P2S camera calibration grid unavailable; storing raw photo: {error}"
                        ));
                    }
                }
            }
            V2CameraKind::GsField { .. } => {
                // F1 / F1 Ultra photos are rotated 180° per a single F1 Ultra owner's report
                // (PiLight#104); not yet confirmed on physical hardware.
                let should_turn = v2_model_turns_camera_180(self.model);
                let field_mm = self.model.default_bed_mm().0;
                let grid_res = match self.gs_grid.take() {
                    Some(g) => Ok(g),
                    None => self.client.gs_camera_grid(),
                };
                match grid_res {
                    Ok(grid) => {
                        match warp_gs_field(&snapshot.jpeg_bytes, &grid, field_mm, should_turn) {
                            Ok(warped) => {
                                self.gs_grid = Some(grid);
                                snapshot.md5_hex = md5_hex(&warped);
                                snapshot.jpeg_bytes = warped;
                                straightened = true;
                                turned_180 = should_turn;
                            }
                            Err(error) => {
                                fallback_reason = Some(format!(
                                    "GS field camera grid warp failed; storing raw photo: {error}"
                                ));
                                if should_turn && let Ok(turned) = turn_half(&snapshot.jpeg_bytes) {
                                    snapshot.md5_hex = md5_hex(&turned);
                                    snapshot.jpeg_bytes = turned;
                                    turned_180 = true;
                                }
                            }
                        }
                    }
                    Err(error) => {
                        fallback_reason = Some(format!(
                            "GS field camera calibration grid unavailable; storing raw photo: {error}"
                        ));
                        if should_turn && let Ok(turned) = turn_half(&snapshot.jpeg_bytes) {
                            snapshot.md5_hex = md5_hex(&turned);
                            snapshot.jpeg_bytes = turned;
                            turned_180 = true;
                        }
                    }
                }
            }
            V2CameraKind::P3Lid { .. }
            | V2CameraKind::X1Lid { .. }
            | V2CameraKind::X1Head { .. } => {}
        }

        Ok(XToolV2CameraCaptureOutcome {
            snapshot,
            straightened,
            turned_180,
            fallback_reason,
        })
    }

    /// Capture a JPEG snapshot from the built-in camera over `file_stream`.
    pub fn capture_camera(
        &mut self,
        kind: Option<V2CameraKind>,
        material_thickness_mm: f64,
    ) -> Result<V2CameraSnapshot, String> {
        self.capture_camera_with_outcome(kind, material_thickness_mm)
            .map(|outcome| outcome.snapshot)
    }

    /// Poll pending instruction-socket events without blocking long.
    pub fn poll_events(&mut self, wait: Duration) -> Result<Vec<V2DeviceEvent>, String> {
        let events = self
            .client
            .next_event(wait)
            .map_err(|error| error.to_string())?;
        for event in &events {
            match event {
                V2DeviceEvent::StateChanged(state) => {
                    self.state = state.clone();
                    if state.is_idle() {
                        self.active_output = false;
                    }
                }
                V2DeviceEvent::Process {
                    action: V2ProcessAction::Finish | V2ProcessAction::Cancel,
                } => {
                    self.active_output = false;
                    self.state.mode = V2WorkMode::Idle;
                    self.state.busy = false;
                    self.state.framing = false;
                }
                V2DeviceEvent::Process {
                    action: V2ProcessAction::Pause,
                } => {
                    self.state.mode = V2WorkMode::WorkPause;
                    self.state.busy = true;
                }
                V2DeviceEvent::Process {
                    action: V2ProcessAction::Start | V2ProcessAction::Resume,
                } => {
                    self.state.mode = V2WorkMode::WorkPlay;
                    self.state.busy = true;
                    self.active_output = true;
                }
                V2DeviceEvent::Process {
                    action: V2ProcessAction::Ready,
                } => {
                    self.state.mode = V2WorkMode::WorkReady;
                }
                V2DeviceEvent::LidChanged { open } => {
                    self.state.lid_open = Some(*open);
                }
                _ => {}
            }
        }
        self.refresh_machine_status();
        Ok(events)
    }

    /// Actively query status from the controller.
    pub fn query_status(&mut self) -> Result<V2DeviceState, String> {
        let state = self
            .client
            .query_status()
            .map_err(|error| error.to_string())?;
        self.state = state.clone();
        if state.is_idle() {
            self.active_output = false;
        }
        self.refresh_machine_status();
        Ok(state)
    }

    /// Pause an active xTool V2 job.
    pub fn pause(&mut self) -> Result<(), String> {
        self.client.pause().map_err(|error| error.to_string())?;
        self.state.mode = V2WorkMode::WorkPause;
        self.state.busy = true;
        self.refresh_machine_status();
        Ok(())
    }

    /// Confirmed emergency stop via `V2Client::stop()` (retries + idle confirmation).
    pub fn emergency_stop(&mut self) -> Result<(), String> {
        let report = self.client.stop().map_err(|error| error.to_string())?;
        self.state = report.final_state;
        self.active_output = !self.state.is_idle();
        self.refresh_machine_status();
        if !report.confirmed_idle {
            return Err(
                "xTool V2 stop was sent, but the controller did not confirm idle".to_string(),
            );
        }
        Ok(())
    }

    /// Disconnect cleanly, stopping any active output first.
    pub fn disconnect(&mut self) -> Result<(), String> {
        let result = if self.active_output && !self.disconnected {
            self.emergency_stop()
        } else {
            Ok(())
        };
        self.disconnected = true;
        self.state = V2DeviceState::default();
        self.refresh_machine_status();
        result
    }

    fn require_known_mode(&self) -> Result<(), String> {
        if self.disconnected || self.state.mode == V2WorkMode::Unknown {
            return Err(
                "Cannot confirm xTool V2 controller state. Refresh status or reconnect.".into(),
            );
        }
        Ok(())
    }

    fn refresh_machine_status(&mut self) {
        self.machine_status.run_state = if self.disconnected {
            MachineRunState::Idle
        } else if self.state.lid_open == Some(true) {
            MachineRunState::Door
        } else {
            match self.state.mode {
                V2WorkMode::WorkPlay => MachineRunState::Run,
                V2WorkMode::WorkPause => MachineRunState::Hold,
                V2WorkMode::Idle | V2WorkMode::WorkDone | V2WorkMode::WorkReady => {
                    MachineRunState::Idle
                }
                V2WorkMode::Unknown => MachineRunState::Unknown,
            }
        };
    }
}

impl Drop for XToolV2RuntimeSession {
    fn drop(&mut self) {
        if self.active_output && !self.disconnected {
            let _ = self.client.stop();
        }
    }
}

/// Active job or frame progress tracker for an xTool V2 session.
pub struct XToolV2RuntimeJob {
    total_units: usize,
    started_at: Instant,
    state: JobState,
    error_message: Option<String>,
    planned_duration_secs: Option<f64>,
    last_status_poll: Instant,
    polls_failing_since: Option<Instant>,
}

impl XToolV2RuntimeJob {
    pub fn start(
        compiled: &XToolV2CompiledJob,
        is_engraving: bool,
        session: &mut XToolV2RuntimeSession,
        planned_duration_secs: Option<f64>,
    ) -> Result<Self, String> {
        let state = session.upload_job(compiled, is_engraving)?;
        Ok(Self::started(
            state,
            compiled.bytes.len(),
            planned_duration_secs,
        ))
    }

    pub(crate) fn start_prepared(
        compiled: &mut PreparedV2Upload,
        is_engraving: bool,
        session: &mut XToolV2RuntimeSession,
        planned_duration_secs: Option<f64>,
    ) -> Result<Self, String> {
        match compiled {
            PreparedV2Upload::Memory(job) => {
                Self::start(job, is_engraving, session, planned_duration_secs)
            }
            PreparedV2Upload::Galvo {
                model,
                file,
                seconds,
                len,
            } => {
                if *model != session.model {
                    return Err("Laser model changed. Prepare the job again.".into());
                }
                let state = session.upload_reader(file, *seconds, is_engraving)?;
                Ok(Self::started(state, *len, planned_duration_secs))
            }
        }
    }

    fn started(state: V2DeviceState, len: usize, planned_duration_secs: Option<f64>) -> Self {
        let initial_job_state = match state.mode {
            V2WorkMode::WorkPlay => JobState::Running,
            V2WorkMode::WorkPause => JobState::Paused,
            _ => JobState::ReadyToRun,
        };
        Self {
            total_units: len.max(1),
            started_at: Instant::now(),
            state: initial_job_state,
            error_message: None,
            planned_duration_secs: planned_duration_secs.filter(|value| *value > 0.0),
            last_status_poll: Instant::now(),
            polls_failing_since: None,
        }
    }

    pub fn start_frame(
        prepared: &XToolV2PreparedFrame,
        session: &mut XToolV2RuntimeSession,
    ) -> Result<Self, String> {
        let frame = session.compile_frame(prepared)?;
        let state = session.upload_frame(&frame)?;
        let initial_job_state = if frame.is_auto_started || state.mode == V2WorkMode::WorkPlay {
            JobState::Running
        } else {
            JobState::ReadyToRun
        };
        Ok(Self {
            total_units: frame.payload.len().max(1),
            started_at: Instant::now(),
            state: initial_job_state,
            error_message: None,
            planned_duration_secs: None,
            last_status_poll: Instant::now(),
            polls_failing_since: None,
        })
    }

    pub fn progress(&self) -> JobProgress {
        let elapsed_secs = self.started_at.elapsed().as_secs_f64();
        let completed = self.state == JobState::Completed;
        let estimated_remaining_secs = if matches!(self.state, JobState::ReadyToRun) {
            self.planned_duration_secs.unwrap_or_default()
        } else if self.state == JobState::Running {
            self.planned_duration_secs
                .map(|duration| (duration - elapsed_secs).max(0.0))
                .unwrap_or_default()
        } else {
            0.0
        };
        JobProgress {
            state: self.state,
            total_lines: self.total_units,
            queued_lines: self.total_units,
            sent_lines: self.total_units,
            acknowledged_lines: if completed { self.total_units } else { 0 },
            elapsed_secs,
            estimated_remaining_secs,
            buffer_fill_bytes: 0,
            error_message: self.error_message.clone(),
            buckets: Vec::new(),
            continuous_frame: None,
            grbl_pause: None,
            depth_pass: None,
            planned_laser_source: None,
            resent_line_batches: 0,
            part: None,
        }
    }

    pub fn tick(&mut self, session: &mut XToolV2RuntimeSession) -> JobProgress {
        if matches!(
            self.state,
            JobState::Completed | JobState::Failed | JobState::Cancelled
        ) {
            return self.progress();
        }
        match session.poll_events(Duration::from_millis(25)) {
            Ok(events) => {
                self.polls_failing_since = None;
                for event in events {
                    match event {
                        V2DeviceEvent::Process {
                            action: V2ProcessAction::Ready,
                        } => {
                            if !matches!(self.state, JobState::Running) {
                                self.state = JobState::ReadyToRun;
                            }
                        }
                        V2DeviceEvent::Process {
                            action: V2ProcessAction::Start | V2ProcessAction::Resume,
                        } => {
                            self.state = JobState::Running;
                        }
                        V2DeviceEvent::Process {
                            action: V2ProcessAction::Pause,
                        } => {
                            self.state = JobState::Paused;
                        }
                        V2DeviceEvent::Process {
                            action: V2ProcessAction::Finish,
                        } => {
                            self.state = JobState::Completed;
                        }
                        V2DeviceEvent::Process {
                            action: V2ProcessAction::Cancel,
                        } => {
                            self.state = JobState::Cancelled;
                        }
                        V2DeviceEvent::Alarm { name, level, .. } => {
                            self.state = JobState::Failed;
                            self.error_message =
                                Some(format!("xTool V2 reported {level} alarm: {name}"));
                        }
                        V2DeviceEvent::StateChanged(state) => {
                            self.apply_device_state(&state);
                        }
                        _ => {}
                    }
                }
                if !matches!(
                    self.state,
                    JobState::Completed | JobState::Failed | JobState::Cancelled
                ) && self.last_status_poll.elapsed() >= XTOOL_V2_STATUS_POLL_INTERVAL
                {
                    self.last_status_poll = Instant::now();
                    if let Ok(state) = session.query_status() {
                        self.apply_device_state(&state);
                    }
                }
            }
            Err(error) => {
                let since = *self.polls_failing_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= XTOOL_V2_POLL_FAILURE_GRACE {
                    self.state = JobState::Failed;
                    self.error_message = Some(format!(
                        "The xTool V2 controller stopped answering status checks for {} seconds: {error}",
                        XTOOL_V2_POLL_FAILURE_GRACE.as_secs()
                    ));
                }
            }
        }
        self.progress()
    }

    fn apply_device_state(&mut self, state: &V2DeviceState) {
        match state.mode {
            V2WorkMode::WorkPlay => self.state = JobState::Running,
            V2WorkMode::WorkPause => self.state = JobState::Paused,
            V2WorkMode::WorkReady => {
                if self.state != JobState::Running {
                    self.state = JobState::ReadyToRun;
                }
            }
            V2WorkMode::WorkDone => {
                self.state = JobState::Completed;
            }
            V2WorkMode::Idle => {
                if matches!(self.state, JobState::Running | JobState::Paused) {
                    self.state = JobState::Completed;
                }
            }
            V2WorkMode::Unknown => {}
        }
    }

    pub fn pause(&mut self, session: &mut XToolV2RuntimeSession) -> Result<JobProgress, String> {
        session.pause()?;
        self.state = JobState::Paused;
        Ok(self.progress())
    }

    pub fn resume(&mut self, _session: &mut XToolV2RuntimeSession) -> Result<JobProgress, String> {
        Err(
            "Press the physical start button on the xTool V2 machine to resume a paused job."
                .to_string(),
        )
    }

    pub fn cancel(&mut self, session: &mut XToolV2RuntimeSession) -> Result<JobProgress, String> {
        session.emergency_stop()?;
        self.state = JobState::Cancelled;
        Ok(self.progress())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use beambench_xtool::v2::{VirtualXToolV2, VirtualXToolV2Config, VirtualXToolV2Model};

    #[test]
    fn unknown_mode_blocks_measurement_until_status_is_confirmed() {
        let server =
            VirtualXToolV2::start(VirtualXToolV2Config::for_model(VirtualXToolV2Model::P3))
                .unwrap();
        let creds = V2PairedCredentials {
            token: "test-pair-token".into(),
            ..Default::default()
        };
        let mut session =
            XToolV2RuntimeSession::connect(server.host(), server.port(), Some("p3"), Some(&creds))
                .unwrap();
        session.state = V2DeviceState::from_gs_cur_mode("unrecognized", "", "");
        session.refresh_machine_status();
        assert_eq!(session.session_state(), SessionState::Error);
        assert_eq!(session.machine_status().run_state, MachineRunState::Unknown);
        assert!(
            session
                .measure(&MachineProfile::default(), None, None)
                .is_err()
        );
        session.query_status().unwrap();
        assert_eq!(session.session_state(), SessionState::Ready);
        assert_eq!(session.machine_status().run_state, MachineRunState::Idle);
    }
}
