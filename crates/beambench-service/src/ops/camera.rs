use beambench_camera as camera_backend;
use beambench_common::{
    AlignmentPointSet, CalibrationPointSet, CalibrationSolveResult, CameraAgentState,
    CameraAlignment, CameraAlignmentSource, CameraArtifactInfo, CameraBackendKind,
    CameraCalibration, CameraDeviceInfo, CameraFrameHandle, CameraOverlayDisplayState,
    CameraOverlayRenderOptions, CameraOverlayRenderResult, CameraOverlayRenderView,
    CameraOverlayRuntimeState, CameraOverlayState, CameraOverlayStatus, NetworkCameraProbeResult,
    SimilarityTransform,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::atomic::Ordering;
use std::time::Duration;
use uuid::Uuid;

use crate::context::{
    PendingCameraCaptureRequest, PendingCameraOverlayRenderRequest, ServiceContext,
};
use crate::error::{ServiceError, ServiceResult};
use crate::ops::profiles::{self, ProfileLookup};
use crate::persist::persist_settings_to_disk;
pub(crate) mod bsl_auto_align;
pub mod bsl_height;
pub(crate) mod bsl_lens;
pub mod pattern_lineup;

/// Replaced pictures kept for a line-up that compares a picture from before
/// a burn with one after it. A few more than the line-up's two, so a picture
/// taken in between does not lose the first.
const RECENT_FRAMES_KEPT: usize = 4;

#[derive(Debug, Clone)]
pub struct CameraCalibrationInput {
    pub camera_id: String,
    pub points: CalibrationPointSet,
}

#[derive(Debug, Clone)]
pub struct SaveCameraCalibrationInput {
    pub camera_id: String,
    pub calibration: beambench_common::CameraCalibration,
}

#[derive(Debug, Clone)]
pub struct CameraAlignmentInput {
    pub physical_bed: bool,
    pub camera_id: Option<String>,
    pub points: AlignmentPointSet,
}

#[derive(Debug, Clone)]
pub struct SaveCameraFrameBytesInput {
    pub camera_id: String,
    pub image_data: Vec<u8>,
    pub width_px: u32,
    pub height_px: u32,
    pub media_type: String,
}

pub const CAMERA_AGENT_SCHEMA_VERSION: u32 = 1;
const OVERLAY_MIN_SCALE: f64 = 0.01;
const OVERLAY_MAX_SCALE: f64 = 20.0;
pub const MAX_CAMERA_FRAME_BYTES: usize = 64 * 1024 * 1024;
const MAX_CAMERA_FRAME_DIMENSION: u32 = 16_384;
const MAX_CAMERA_FRAME_PIXELS: u64 = 40_000_000;
const MAX_CAMERA_DECODE_BYTES: u64 = 256 * 1024 * 1024;
const APP_ASSIST_TIMEOUT: Duration = Duration::from_secs(15);
#[cfg(test)]
static APP_ASSIST_TIMEOUT_OVERRIDE_MS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

fn app_assist_timeout() -> Duration {
    #[cfg(test)]
    {
        let ms = APP_ASSIST_TIMEOUT_OVERRIDE_MS.load(Ordering::Relaxed);
        if ms > 0 {
            return Duration::from_millis(ms);
        }
    }
    APP_ASSIST_TIMEOUT
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CameraCaptureAgentInput {
    pub camera_id: Option<String>,
    pub output_path: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CameraOverlayDisplayUpdate {
    pub overlay_visible: Option<bool>,
    pub overlay_opacity: Option<f64>,
    pub overlay_adjust_mode: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CameraOverlayTransformPatch {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub scale: Option<f64>,
    pub rotation_deg: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CameraOverlayTransformCommand {
    #[serde(default)]
    pub set: Option<CameraOverlayTransformPatch>,
    #[serde(default)]
    pub nudge: Option<CameraOverlayNudge>,
    #[serde(default)]
    pub scale_factor: Option<f64>,
    #[serde(default)]
    pub rotate_deg: Option<f64>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct CameraOverlayNudge {
    pub dx: f64,
    pub dy: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraOverlayRenderRequest {
    pub frame_id: Option<String>,
    pub output_path: String,
    pub view: CameraOverlayRenderView,
    pub keep: bool,
}

fn lock_err(name: &str, e: impl std::fmt::Display) -> ServiceError {
    ServiceError::internal(format!("Failed to lock {name}: {e}"))
}

pub(crate) fn current_devices(ctx: &ServiceContext) -> ServiceResult<Vec<CameraDeviceInfo>> {
    let mut devices = {
        let override_guard = ctx
            .camera_devices_override
            .lock()
            .map_err(|e| lock_err("camera_devices_override", e))?;
        override_guard
            .clone()
            .unwrap_or_else(camera_backend::list_cameras)
    };
    if let Ok(profile) = active_profile(ctx)
        && let Some(url) = profile.network_camera_url.as_deref()
        && let Ok(net_device) = camera_backend::network_camera_device_info(url)
        && !devices.iter().any(|d| d.camera_id == net_device.camera_id)
    {
        devices.push(net_device);
    }
    Ok(devices)
}

pub(crate) fn ensure_device(
    ctx: &ServiceContext,
    camera_id: &str,
) -> ServiceResult<CameraDeviceInfo> {
    ensure_device_in(ctx, camera_id, &current_devices(ctx)?)
}

fn ensure_device_in(
    ctx: &ServiceContext,
    camera_id: &str,
    devices: &[CameraDeviceInfo],
) -> ServiceResult<CameraDeviceInfo> {
    if let Some(exact) = devices
        .iter()
        .find(|camera| camera.camera_id == camera_id)
        .cloned()
    {
        return Ok(exact);
    }

    let profile = active_profile(ctx).ok();
    let is_active_camera = profile
        .as_ref()
        .and_then(|p| p.selected_camera_id.as_deref())
        == Some(camera_id);
    let saved_name = if is_active_camera {
        profile
            .as_ref()
            .and_then(|p| p.selected_camera_name.as_deref())
    } else {
        profile
            .as_ref()
            .and_then(|p| p.camera_configs.get(camera_id))
            .and_then(|cfg| cfg.display_name.as_deref())
    };
    let prefer_bsl_factory = profile.as_ref().is_some_and(|p| p.firmware_type == "bsl");

    if let Some(matched) =
        camera_backend::match_camera_device(camera_id, saved_name, prefer_bsl_factory, devices)
            .cloned()
    {
        if is_active_camera && matched.camera_id != camera_id {
            let _ = reconcile_active_profile_camera_with_devices(ctx, devices);
        }
        return Ok(matched);
    }

    Err(ServiceError::not_found(format!(
        "Camera '{camera_id}' not found"
    )))
}

fn sync_camera_config_entry(
    profile: &mut beambench_core::MachineProfile,
    camera_id: &str,
    display_name: Option<String>,
    calibration: Option<CameraCalibration>,
    alignment: Option<CameraAlignment>,
) {
    if calibration.is_none() && alignment.is_none() {
        profile.camera_configs.remove(camera_id);
        return;
    }
    let existing_name = profile
        .camera_configs
        .get(camera_id)
        .and_then(|cfg| cfg.display_name.clone());
    profile.camera_configs.insert(
        camera_id.to_string(),
        beambench_core::SavedCameraConfig {
            display_name: display_name.or(existing_name),
            calibration,
            alignment,
        },
    );
}

/// Both the saved record and the physical device must be unambiguous.
/// Keep unresolved archives intact until the camera can be identified.
pub(super) fn restore_camera_config(
    configs: &mut std::collections::BTreeMap<String, beambench_core::SavedCameraConfig>,
    camera_id: &str,
    bsl: bool,
    devices: &[CameraDeviceInfo],
) -> Option<beambench_core::SavedCameraConfig> {
    let device = devices.iter().find(|device| device.camera_id == camera_id);
    if let Some(config) = configs.get_mut(camera_id) {
        if let Some(device) = device {
            config.display_name = Some(device.display_name.clone());
        }
        return Some(config.clone());
    }
    let device = device?;
    let mut matches = configs.iter().filter(|(id, config)| {
        camera_backend::match_camera_device(id, config.display_name.as_deref(), bsl, devices)
            .is_some_and(|matched| matched.camera_id == camera_id)
    });
    let old_id = matches.next()?.0.clone();
    if matches.next().is_some() {
        return None;
    }
    let mut config = configs.remove(&old_id)?;
    config.display_name = Some(device.display_name.clone());
    configs.insert(camera_id.to_owned(), config.clone());
    Some(config)
}

fn reconcile_active_profile_camera_with_devices(
    ctx: &ServiceContext,
    devices: &[CameraDeviceInfo],
) -> ServiceResult<Option<beambench_core::MachineProfile>> {
    let Ok(profile) = active_profile(ctx) else {
        return Ok(None);
    };
    let Some(saved_id) = profile.selected_camera_id.as_deref() else {
        return Ok(Some(profile));
    };

    if let Some(exact) = devices.iter().find(|device| device.camera_id == saved_id) {
        if profile.selected_camera_name.is_none() {
            let saved_id_owned = saved_id.to_string();
            let display_name = exact.display_name.clone();
            let updated = update_active_profile(ctx, |p| {
                if p.selected_camera_id.as_deref() == Some(saved_id_owned.as_str())
                    && p.selected_camera_name.is_none()
                {
                    p.selected_camera_name = Some(display_name.clone());
                    if let Some(cfg) = p.camera_configs.get_mut(&saved_id_owned)
                        && cfg.display_name.is_none()
                    {
                        cfg.display_name = Some(display_name.clone());
                    }
                }
                Ok(())
            })?;
            return Ok(Some(updated));
        }
        return Ok(Some(profile));
    }

    let prefer_bsl_factory = profile.firmware_type == "bsl";
    let Some(matched) = camera_backend::match_camera_device(
        saved_id,
        profile.selected_camera_name.as_deref(),
        prefer_bsl_factory,
        devices,
    ) else {
        return Ok(Some(profile));
    };

    if matched.camera_id == saved_id {
        return Ok(Some(profile));
    }

    let old_id = saved_id.to_string();
    let new_id = matched.camera_id.clone();
    let new_name = matched.display_name.clone();
    let updated = update_active_profile(ctx, |p| {
        if p.selected_camera_id.as_deref() != Some(old_id.as_str()) {
            return Ok(());
        }
        p.selected_camera_id = Some(new_id.clone());
        p.selected_camera_name = Some(new_name.clone());
        let moved = p.camera_configs.remove(&old_id);
        if p.camera_calibration.is_some() || p.camera_alignment.is_some() {
            sync_camera_config_entry(
                p,
                &new_id,
                Some(new_name.clone()),
                p.camera_calibration.clone(),
                p.camera_alignment.clone(),
            );
        } else if let Some(mut cfg) = moved
            && (cfg.calibration.is_some() || cfg.alignment.is_some())
        {
            cfg.display_name = Some(new_name.clone());
            p.camera_configs.insert(new_id.clone(), cfg);
        }
        Ok(())
    })?;
    Ok(Some(updated))
}

pub(crate) fn reconcile_active_profile_camera(
    ctx: &ServiceContext,
) -> ServiceResult<Option<beambench_core::MachineProfile>> {
    if active_profile(ctx).is_err() {
        return Ok(None);
    }
    let devices = current_devices(ctx)?;
    reconcile_active_profile_camera_with_devices(ctx, &devices)
}

fn active_profile(ctx: &ServiceContext) -> ServiceResult<beambench_core::MachineProfile> {
    let active_profile_id = profiles::get_active_profile_id(ctx)?.ok_or_else(|| {
        ServiceError::invalid_state("[no_active_machine_profile] No active machine profile")
    })?;
    profiles::get_profile(ctx, ProfileLookup::Id(active_profile_id))
}

fn update_active_profile<F>(
    ctx: &ServiceContext,
    mutator: F,
) -> ServiceResult<beambench_core::MachineProfile>
where
    F: FnOnce(&mut beambench_core::MachineProfile) -> ServiceResult<()>,
{
    // The profile is read, changed and written back whole, so the gate
    // covers all three steps.
    let settings_edit = ctx.lock_settings_edits();
    let mut profile = active_profile(ctx)?;
    mutator(&mut profile)?;

    {
        let mut settings = ctx.settings.lock().map_err(|e| lock_err("settings", e))?;
        let stored = settings
            .machine_profiles
            .iter_mut()
            .find(|candidate| candidate.id == profile.id)
            .ok_or_else(|| ServiceError::not_found("Active profile not found"))?;
        *stored = profile.clone();
    }
    drop(settings_edit);
    persist_settings_to_disk(ctx);
    ctx.emit_event(
        "profile.saved",
        json!({
            "profile": crate::events::profile_summary(&profile),
        }),
    );
    Ok(profile)
}

fn set_selected_camera_id(
    ctx: &ServiceContext,
    camera_id: String,
) -> ServiceResult<beambench_core::MachineProfile> {
    let devices = current_devices(ctx)?;
    reconcile_active_profile_camera_with_devices(ctx, &devices)?;
    let device = ensure_device_in(ctx, &camera_id, &devices)?;
    let canonical_id = device.camera_id.clone();
    let previous_profile = active_profile(ctx)?;
    let selection_changed =
        previous_profile.selected_camera_id.as_deref() != Some(canonical_id.as_str());
    let profile = update_active_profile(ctx, |profile| {
        if selection_changed {
            if let Some(old_id) = profile.selected_camera_id.clone()
                && (profile.camera_calibration.is_some() || profile.camera_alignment.is_some())
            {
                let old_name = profile.selected_camera_name.clone();
                let old_cal = profile.camera_calibration.clone();
                let old_align = profile.camera_alignment.clone();
                sync_camera_config_entry(profile, &old_id, old_name, old_cal, old_align);
            }
            profile.selected_camera_id = Some(canonical_id.clone());
            profile.selected_camera_name = Some(device.display_name.clone());
            if let Some(restored) = restore_camera_config(
                &mut profile.camera_configs,
                &canonical_id,
                profile.firmware_type == "bsl",
                &devices,
            ) {
                profile.camera_calibration = restored.calibration;
                profile.camera_alignment = restored.alignment;
            } else {
                profile.camera_calibration = None;
                profile.camera_alignment = None;
            }
        } else {
            profile.selected_camera_id = Some(canonical_id.clone());
            profile.selected_camera_name = Some(device.display_name.clone());
            if let Some(cfg) = profile.camera_configs.get_mut(&canonical_id) {
                cfg.display_name = Some(device.display_name.clone());
            }
        }
        Ok(())
    })?;
    if selection_changed {
        clear_cached_camera_state_for_profile(ctx, profile.id)?;
    }
    Ok(profile)
}

fn current_profile_and_camera_id(
    ctx: &ServiceContext,
    requested_camera_id: Option<String>,
) -> ServiceResult<(beambench_core::MachineProfile, String)> {
    match requested_camera_id {
        Some(camera_id) => {
            let profile = set_selected_camera_id(ctx, camera_id)?;
            let selected_id = profile.selected_camera_id.clone().ok_or_else(|| {
                ServiceError::invalid_state("No camera selected on the active profile")
            })?;
            Ok((profile, selected_id))
        }
        None => {
            let _ = reconcile_active_profile_camera(ctx)?;
            let profile = active_profile(ctx)?;
            let camera_id = profile.selected_camera_id.clone().ok_or_else(|| {
                ServiceError::invalid_state("No camera selected on the active profile")
            })?;
            let device = ensure_device(ctx, &camera_id)?;
            Ok((profile, device.camera_id))
        }
    }
}

fn current_frame_for_profile(
    ctx: &ServiceContext,
    profile_id: beambench_core::MachineProfileId,
) -> ServiceResult<Option<CameraFrameHandle>> {
    let frames = ctx
        .camera_frames
        .lock()
        .map_err(|e| lock_err("camera_frames", e))?;
    Ok(frames.get(&profile_id).cloned())
}

fn camera_dimensions_for_profile(
    ctx: &ServiceContext,
    profile: &beambench_core::MachineProfile,
    camera_id: &str,
) -> ServiceResult<Option<(u32, u32)>> {
    if let Some(frame) = current_frame_for_profile(ctx, profile.id)? {
        return Ok(Some((frame.width_px, frame.height_px)));
    }
    let device = ensure_device(ctx, camera_id)?;
    if device.width_px > 0 && device.height_px > 0 {
        Ok(Some((device.width_px, device.height_px)))
    } else {
        Ok(None)
    }
}

/// delete a frame's backing PNG file, swallowing any I/O error
/// (file already gone, never materialized, permission issue) — we don't
/// want cleanup-on-best-effort to surface errors to callers.
fn delete_frame_file(frame: &CameraFrameHandle) {
    if frame.file_path.is_empty() {
        return;
    }
    let _ = std::fs::remove_file(&frame.file_path);
}

pub(crate) fn clear_cached_camera_state_for_profile(
    ctx: &ServiceContext,
    profile_id: beambench_core::MachineProfileId,
) -> ServiceResult<()> {
    clear_frame_for_profile(ctx, profile_id)?;
    let mut runtime = ctx
        .camera_overlay_runtime
        .lock()
        .map_err(|e| lock_err("camera_overlay_runtime", e))?;
    runtime.remove(&profile_id);
    Ok(())
}

fn clear_frame_for_profile(
    ctx: &ServiceContext,
    profile_id: beambench_core::MachineProfileId,
) -> ServiceResult<()> {
    let mut frames = ctx
        .camera_frames
        .lock()
        .map_err(|e| lock_err("camera_frames", e))?;
    if let Some(prev) = frames.remove(&profile_id) {
        delete_frame_file(&prev);
    }
    drop(frames);
    let mut recent = ctx
        .camera_recent_frames
        .lock()
        .map_err(|e| lock_err("camera_recent_frames", e))?;
    recent.retain(|(owner, frame)| {
        let keep = *owner != profile_id;
        if !keep {
            delete_frame_file(frame);
        }
        keep
    });
    Ok(())
}

/// A picture this profile's camera took, by its handle: the current one or
/// one of the few it replaced.
pub(crate) fn frame_by_id(
    ctx: &ServiceContext,
    profile_id: beambench_core::MachineProfileId,
    handle_id: &str,
) -> ServiceResult<Option<CameraFrameHandle>> {
    if let Some(frame) =
        current_frame_for_profile(ctx, profile_id)?.filter(|frame| frame.handle_id == handle_id)
    {
        return Ok(Some(frame));
    }
    let recent = ctx
        .camera_recent_frames
        .lock()
        .map_err(|e| lock_err("camera_recent_frames", e))?;
    Ok(recent
        .iter()
        .find(|(owner, frame)| *owner == profile_id && frame.handle_id == handle_id)
        .map(|(_, frame)| frame.clone()))
}

fn frame_format(media_type: &str) -> ServiceResult<(&'static str, image::ImageFormat)> {
    match media_type {
        "image/png" => Ok(("png", image::ImageFormat::Png)),
        "image/jpeg" => Ok(("jpg", image::ImageFormat::Jpeg)),
        other => Err(ServiceError::invalid_input(format!(
            "Unsupported camera frame media type '{other}'"
        ))),
    }
}

fn validate_camera_frame(
    input: &SaveCameraFrameBytesInput,
    expected_format: image::ImageFormat,
) -> ServiceResult<(u32, u32)> {
    if input.image_data.is_empty() {
        return Err(ServiceError::invalid_input("Camera frame is empty"));
    }
    if input.image_data.len() > MAX_CAMERA_FRAME_BYTES {
        return Err(ServiceError::invalid_input(format!(
            "Camera frame exceeds the {} MiB limit",
            MAX_CAMERA_FRAME_BYTES / (1024 * 1024)
        )));
    }

    let actual_format = image::guess_format(&input.image_data).map_err(|_| {
        ServiceError::invalid_input("Camera frame is not a valid PNG or JPEG image")
    })?;
    if actual_format != expected_format {
        return Err(ServiceError::invalid_input(
            "Camera frame bytes do not match the declared media type",
        ));
    }

    let (width_px, height_px) =
        image::ImageReader::with_format(std::io::Cursor::new(&input.image_data), actual_format)
            .into_dimensions()
            .map_err(|_| ServiceError::invalid_input("Camera frame could not be decoded"))?;
    let pixel_count = u64::from(width_px) * u64::from(height_px);
    if width_px == 0
        || height_px == 0
        || width_px > MAX_CAMERA_FRAME_DIMENSION
        || height_px > MAX_CAMERA_FRAME_DIMENSION
        || pixel_count > MAX_CAMERA_FRAME_PIXELS
    {
        return Err(ServiceError::invalid_input(
            "Camera frame dimensions exceed supported limits",
        ));
    }
    if width_px != input.width_px || height_px != input.height_px {
        return Err(ServiceError::invalid_input(format!(
            "Camera frame dimensions are {width_px}x{height_px}, not the declared {}x{}",
            input.width_px, input.height_px
        )));
    }

    let mut decoder =
        image::ImageReader::with_format(std::io::Cursor::new(&input.image_data), actual_format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_CAMERA_FRAME_DIMENSION);
    limits.max_image_height = Some(MAX_CAMERA_FRAME_DIMENSION);
    limits.max_alloc = Some(MAX_CAMERA_DECODE_BYTES);
    decoder.limits(limits);
    decoder
        .decode()
        .map_err(|_| ServiceError::invalid_input("Camera frame could not be decoded"))?;
    Ok((width_px, height_px))
}

fn validate_overlay_transform(transform: &SimilarityTransform, label: &str) -> ServiceResult<()> {
    if !transform.scale.is_finite()
        || !transform.rotation_deg.is_finite()
        || !transform.translation_x.is_finite()
        || !transform.translation_y.is_finite()
    {
        return Err(ServiceError::invalid_input(format!(
            "{label} transform must contain finite values"
        )));
    }
    if transform.scale <= 0.0 {
        return Err(ServiceError::invalid_input(format!(
            "{label} scale must be greater than zero"
        )));
    }
    Ok(())
}

fn validate_camera_calibration(calibration: &CameraCalibration) -> ServiceResult<()> {
    validate_overlay_transform(&calibration.transform, "Camera calibration")?;
    let pixel_count =
        u64::from(calibration.image_width_px) * u64::from(calibration.image_height_px);
    if calibration.image_width_px == 0
        || calibration.image_height_px == 0
        || calibration.image_width_px > MAX_CAMERA_FRAME_DIMENSION
        || calibration.image_height_px > MAX_CAMERA_FRAME_DIMENSION
        || pixel_count > MAX_CAMERA_FRAME_PIXELS
    {
        return Err(ServiceError::invalid_input(
            "Camera calibration dimensions exceed supported limits",
        ));
    }
    if !calibration.rmse_px.is_finite() || calibration.rmse_px < 0.0 {
        return Err(ServiceError::invalid_input(
            "Camera calibration RMSE must be a non-negative finite value",
        ));
    }
    if !calibration.quality_score.is_finite() || !(0.0..=1.0).contains(&calibration.quality_score) {
        return Err(ServiceError::invalid_input(
            "Camera calibration quality must be between 0 and 1",
        ));
    }
    Ok(())
}

fn validate_camera_alignment(alignment: &CameraAlignment) -> ServiceResult<()> {
    validate_overlay_transform(&alignment.transform, "Camera alignment")?;
    if let Some(dims) = alignment.centered_bed_mm
        && dims.iter().any(|d| !d.is_finite() || *d <= 0.0)
    {
        return Err(ServiceError::invalid_input(
            "Invalid camera alignment bed dimensions",
        ));
    }
    match (alignment.image_width_px, alignment.image_height_px) {
        (Some(width_px), Some(height_px))
            if width_px > 0
                && height_px > 0
                && width_px <= MAX_CAMERA_FRAME_DIMENSION
                && height_px <= MAX_CAMERA_FRAME_DIMENSION
                && u64::from(width_px) * u64::from(height_px) <= MAX_CAMERA_FRAME_PIXELS => {}
        (None, None) => {}
        _ => {
            return Err(ServiceError::invalid_input(
                "Camera alignment frame dimensions are incomplete or unsupported",
            ));
        }
    }
    if let Some(warp) = alignment.image_warp.as_ref() {
        let output_pixels = u64::from(warp.output_width_px) * u64::from(warp.output_height_px);
        if alignment.image_width_px.is_none()
            || alignment.image_height_px.is_none()
            || warp.output_width_px == 0
            || warp.output_height_px == 0
            || warp.output_width_px > MAX_CAMERA_FRAME_DIMENSION
            || warp.output_height_px > MAX_CAMERA_FRAME_DIMENSION
            || output_pixels > MAX_CAMERA_FRAME_PIXELS
        {
            return Err(ServiceError::invalid_input(
                "Camera correction dimensions are incomplete or unsupported",
            ));
        }
        if warp.homography.iter().any(|value| !value.is_finite())
            || !warp.radial_coefficient.is_finite()
            || !(-0.45..=2.0).contains(&warp.radial_coefficient)
        {
            return Err(ServiceError::invalid_input(
                "Camera correction must contain finite, supported values",
            ));
        }
        if warp.pinhole_lens.is_some() && warp.fisheye_lens.is_some() {
            return Err(ServiceError::invalid_input(
                "Conflicting camera lens models",
            ));
        }
        let lens = warp
            .pinhole_lens
            .map(beambench_common::camera::LensModel::Pinhole)
            .or(warp
                .fisheye_lens
                .map(beambench_common::camera::LensModel::Fisheye));
        let mut projective_sign = None;
        for x in [-1.0_f64, -0.5, 0.0, 0.5, 1.0] {
            for y in [-1.0_f64, -0.5, 0.0, 0.5, 1.0] {
                let (x, y) = if let Some(lens) = lens {
                    if warp.radial_coefficient != 0.0 {
                        return Err(ServiceError::invalid_input(
                            "Conflicting camera lens models",
                        ));
                    }
                    let w = f64::from(alignment.image_width_px.unwrap());
                    let h = f64::from(alignment.image_height_px.unwrap());
                    let (u, v) = lens
                        .undistort_pixel(((x + 1.) * w / 2., (y + 1.) * h / 2.))
                        .ok_or_else(|| {
                            ServiceError::invalid_input("Unstable camera lens correction")
                        })?;
                    (2. * u / w - 1., 2. * v / h - 1.)
                } else {
                    (x, y)
                };
                let radial_denominator = 1.0 + warp.radial_coefficient * (x * x + y * y);
                if radial_denominator <= 0.1 {
                    return Err(ServiceError::invalid_input(
                        "Camera radial correction folds inside the captured frame",
                    ));
                }
                let corrected_x = x / radial_denominator;
                let corrected_y = y / radial_denominator;
                let projective_denominator = warp.homography[6] * corrected_x
                    + warp.homography[7] * corrected_y
                    + warp.homography[8];
                if !projective_denominator.is_finite() || projective_denominator.abs() < 1e-8 {
                    return Err(ServiceError::invalid_input(
                        "Camera perspective correction is unstable inside the captured frame",
                    ));
                }
                let sign = projective_denominator.is_sign_positive();
                if projective_sign.is_some_and(|expected| expected != sign) {
                    return Err(ServiceError::invalid_input(
                        "Camera perspective correction folds inside the captured frame",
                    ));
                }
                projective_sign = Some(sign);
            }
        }
    }
    if !alignment.rmse_mm.is_finite() || alignment.rmse_mm < 0.0 {
        return Err(ServiceError::invalid_input(
            "Camera alignment RMSE must be a non-negative finite value",
        ));
    }
    if !alignment.quality_score.is_finite() || !(0.0..=1.0).contains(&alignment.quality_score) {
        return Err(ServiceError::invalid_input(
            "Camera alignment quality must be between 0 and 1",
        ));
    }
    Ok(())
}

pub fn camera_frame_dir() -> std::path::PathBuf {
    camera_backend::frame_dir()
}

fn is_camera_frame_path(path: &std::path::Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| matches!(ext.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg"))
            .unwrap_or(false)
}

pub fn cleanup_stale_frame_files() -> usize {
    let dir = camera_frame_dir();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return 0;
    };

    let mut deleted = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        if !is_camera_frame_path(&path) {
            continue;
        }
        match std::fs::remove_file(&path) {
            Ok(()) => deleted += 1,
            Err(error) => {
                tracing::warn!(path = %path.display(), error = %error, "Failed to delete stale camera frame");
            }
        }
    }
    deleted
}

fn frame_dir() -> std::path::PathBuf {
    camera_frame_dir()
}

fn store_frame_for_profile(
    ctx: &ServiceContext,
    profile_id: beambench_core::MachineProfileId,
    frame: CameraFrameHandle,
) -> ServiceResult<CameraFrameHandle> {
    let mut frames = ctx
        .camera_frames
        .lock()
        .map_err(|e| lock_err("camera_frames", e))?;
    // Keep the last few replaced pictures and delete older ones, so temp
    // files don't accumulate across captures.
    if let Some(prev) = frames.insert(profile_id, frame.clone()) {
        drop(frames);
        let mut recent = ctx
            .camera_recent_frames
            .lock()
            .map_err(|e| lock_err("camera_recent_frames", e))?;
        recent.push((profile_id, prev));
        let excess = recent.len().saturating_sub(RECENT_FRAMES_KEPT);
        for (_, old) in recent.drain(..excess) {
            delete_frame_file(&old);
        }
    }
    Ok(frame)
}

fn centered_camera_bed(profile: &beambench_core::MachineProfile) -> Option<[f64; 2]> {
    if let Some(alignment) = &profile.camera_alignment {
        return alignment.centered_bed_mm;
    }
    (profile.camera_calibration.is_none()
        && profile.firmware_type == "bsl"
        && !profile.rotary_enabled)
        .then_some([profile.bed_width_mm, profile.bed_height_mm])
}

fn overlay_workspace_dims(
    ctx: &ServiceContext,
    profile: &beambench_core::MachineProfile,
) -> (f64, f64) {
    centered_camera_bed(profile)
        .map(Into::into)
        .unwrap_or_else(|| active_workspace_dims(ctx, profile))
}

fn active_workspace_dims(
    ctx: &ServiceContext,
    profile: &beambench_core::MachineProfile,
) -> (f64, f64) {
    if let Ok(project) = ctx.project.lock()
        && let Some(project) = project.as_ref()
    {
        return (
            project.workspace.bed_width_mm.max(0.0),
            project.workspace.bed_height_mm.max(0.0),
        );
    }
    (
        profile.bed_width_mm.max(0.0),
        profile.bed_height_mm.max(0.0),
    )
}

pub fn fit_camera_overlay_to_bed(
    width_px: u32,
    height_px: u32,
    bed_width_mm: f64,
    bed_height_mm: f64,
) -> SimilarityTransform {
    if width_px == 0 || height_px == 0 || bed_width_mm <= 0.0 || bed_height_mm <= 0.0 {
        return SimilarityTransform::default();
    }
    let width = width_px as f64;
    let height = height_px as f64;
    let scale = (bed_width_mm / width).min(bed_height_mm / height);
    SimilarityTransform {
        scale,
        rotation_deg: 0.0,
        translation_x: (bed_width_mm - width * scale) / 2.0,
        translation_y: (bed_height_mm - height * scale) / 2.0,
    }
}

fn frame_matches_saved_mapping(
    frame: &CameraFrameHandle,
    alignment: Option<&CameraAlignment>,
    calibration: Option<&CameraCalibration>,
) -> bool {
    if let Some(alignment) = alignment {
        return match (alignment.image_width_px, alignment.image_height_px) {
            (Some(width_px), Some(height_px)) => {
                width_px == frame.width_px && height_px == frame.height_px
            }
            (None, None) => true,
            _ => false,
        };
    }
    if let Some(calibration) = calibration {
        return calibration.image_width_px == frame.width_px
            && calibration.image_height_px == frame.height_px;
    }
    false
}

fn saved_mapping_expected_dimensions(
    alignment: Option<&CameraAlignment>,
    calibration: Option<&CameraCalibration>,
) -> Option<(u32, u32)> {
    if let Some(alignment) = alignment {
        return match (alignment.image_width_px, alignment.image_height_px) {
            (Some(width_px), Some(height_px)) => Some((width_px, height_px)),
            (Some(width_px), None) => Some((width_px, 0)),
            (None, Some(height_px)) => Some((0, height_px)),
            (None, None) => None,
        };
    }
    calibration.map(|c| (c.image_width_px, c.image_height_px))
}

fn saved_mapping_applies_to_overlay(overlay: &CameraOverlayState) -> bool {
    let has_mapping = overlay.alignment.is_some() || overlay.calibration.is_some();
    if !has_mapping {
        return false;
    }
    overlay.frame.as_ref().is_none_or(|frame| {
        frame_matches_saved_mapping(
            frame,
            overlay.alignment.as_ref(),
            overlay.calibration.as_ref(),
        )
    })
}

fn effective_overlay_dimensions(
    profile: &beambench_core::MachineProfile,
    frame: &CameraFrameHandle,
) -> (u32, u32) {
    if !frame_matches_saved_mapping(
        frame,
        profile.camera_alignment.as_ref(),
        profile.camera_calibration.as_ref(),
    ) {
        return (frame.width_px, frame.height_px);
    }
    profile
        .camera_alignment
        .as_ref()
        .and_then(|alignment| alignment.image_warp.as_ref())
        .map(|warp| (warp.output_width_px, warp.output_height_px))
        .unwrap_or((frame.width_px, frame.height_px))
}

fn transform_center(width_px: u32, height_px: u32, transform: &SimilarityTransform) -> (f64, f64) {
    map_camera_pixel_to_workspace(width_px as f64 / 2.0, height_px as f64 / 2.0, transform)
}

fn map_camera_pixel_to_workspace(x: f64, y: f64, transform: &SimilarityTransform) -> (f64, f64) {
    let rotation_rad = transform.rotation_deg.to_radians();
    let cos = rotation_rad.cos();
    let sin = rotation_rad.sin();
    (
        transform.scale * (cos * x - sin * y) + transform.translation_x,
        transform.scale * (sin * x + cos * y) + transform.translation_y,
    )
}

fn transform_keeping_center(
    width_px: u32,
    height_px: u32,
    start: &SimilarityTransform,
    scale: f64,
    rotation_deg: f64,
) -> SimilarityTransform {
    let (center_x, center_y) = transform_center(width_px, height_px, start);
    let center_px_x = width_px as f64 / 2.0;
    let center_px_y = height_px as f64 / 2.0;
    let rotation_rad = rotation_deg.to_radians();
    let cos = rotation_rad.cos();
    let sin = rotation_rad.sin();
    let rotated_x = scale * (cos * center_px_x - sin * center_px_y);
    let rotated_y = scale * (sin * center_px_x + cos * center_px_y);
    SimilarityTransform {
        scale,
        rotation_deg,
        translation_x: center_x - rotated_x,
        translation_y: center_y - rotated_y,
    }
}

fn runtime_for_profile(
    ctx: &ServiceContext,
    profile_id: beambench_core::MachineProfileId,
) -> ServiceResult<CameraOverlayRuntimeState> {
    let runtime = ctx
        .camera_overlay_runtime
        .lock()
        .map_err(|e| lock_err("camera_overlay_runtime", e))?;
    Ok(runtime.get(&profile_id).cloned().unwrap_or_default())
}

fn set_runtime_for_profile(
    ctx: &ServiceContext,
    profile_id: beambench_core::MachineProfileId,
    runtime: CameraOverlayRuntimeState,
) -> ServiceResult<CameraOverlayRuntimeState> {
    {
        let mut guard = ctx
            .camera_overlay_runtime
            .lock()
            .map_err(|e| lock_err("camera_overlay_runtime", e))?;
        guard.insert(profile_id, runtime.clone());
    }
    emit_overlay_runtime_updated(ctx)?;
    Ok(runtime)
}

fn mutate_runtime_for_profile<F>(
    ctx: &ServiceContext,
    profile_id: beambench_core::MachineProfileId,
    mutator: F,
) -> ServiceResult<CameraOverlayRuntimeState>
where
    F: FnOnce(&mut CameraOverlayRuntimeState),
{
    let mut runtime = runtime_for_profile(ctx, profile_id)?;
    mutator(&mut runtime);
    set_runtime_for_profile(ctx, profile_id, runtime)
}

fn effective_transform(
    overlay: &CameraOverlayState,
    runtime: &CameraOverlayRuntimeState,
) -> Option<SimilarityTransform> {
    if (runtime.draft_dirty || runtime.overlay_adjust_mode)
        && let Some(transform) = runtime.draft_overlay_transform.clone()
    {
        return Some(transform);
    }
    if saved_mapping_applies_to_overlay(overlay) {
        return overlay
            .alignment
            .as_ref()
            .map(|alignment| alignment.transform.clone())
            .or_else(|| {
                overlay
                    .calibration
                    .as_ref()
                    .map(|calibration| calibration.transform.clone())
            });
    }
    runtime.draft_overlay_transform.clone()
}

fn saved_profile_transform(
    profile: &beambench_core::MachineProfile,
) -> Option<SimilarityTransform> {
    profile
        .camera_alignment
        .as_ref()
        .map(|alignment| alignment.transform.clone())
        .or_else(|| {
            profile
                .camera_calibration
                .as_ref()
                .map(|calibration| calibration.transform.clone())
        })
}

fn display_status(
    overlay: &CameraOverlayState,
    runtime: &CameraOverlayRuntimeState,
) -> CameraOverlayStatus {
    if overlay.frame.is_none() {
        CameraOverlayStatus::NoFrame
    } else if runtime.draft_dirty {
        CameraOverlayStatus::UnsavedChanges
    } else if runtime.overlay_adjust_mode {
        CameraOverlayStatus::AdjustingOverlay
    } else if saved_mapping_applies_to_overlay(overlay) {
        CameraOverlayStatus::SavedAlignment
    } else if runtime.draft_overlay_transform.is_some() {
        CameraOverlayStatus::PreviewFittedToBed
    } else {
        CameraOverlayStatus::NoAlignment
    }
}

fn display_state(
    overlay: &CameraOverlayState,
    runtime: &CameraOverlayRuntimeState,
) -> CameraOverlayDisplayState {
    let effective = effective_transform(overlay, runtime);
    CameraOverlayDisplayState {
        overlay_visible: runtime.overlay_visible,
        overlay_opacity: runtime.overlay_opacity,
        draft_overlay_transform: runtime.draft_overlay_transform.clone(),
        draft_base_transform: runtime.draft_base_transform.clone(),
        draft_dirty: runtime.draft_dirty,
        overlay_adjust_mode: runtime.overlay_adjust_mode,
        status: display_status(overlay, runtime),
        effective_transform: effective,
    }
}

fn emit_overlay_runtime_updated(ctx: &ServiceContext) -> ServiceResult<()> {
    let state = get_camera_state(ctx)?;
    ctx.emit_event(
        "camera.overlay.runtime.updated",
        serde_json::to_value(state).unwrap_or_default(),
    );
    Ok(())
}

fn apply_capture_overlay_defaults(
    ctx: &ServiceContext,
    profile: &beambench_core::MachineProfile,
    frame: &CameraFrameHandle,
) -> ServiceResult<()> {
    let has_saved_mapping =
        profile.camera_alignment.is_some() || profile.camera_calibration.is_some();
    let dimensions_match = frame_matches_saved_mapping(
        frame,
        profile.camera_alignment.as_ref(),
        profile.camera_calibration.as_ref(),
    );
    let alignment_needs_binding = dimensions_match
        && profile.camera_alignment.as_ref().is_some_and(|alignment| {
            alignment.image_width_px.is_none() && alignment.image_height_px.is_none()
        });

    let profile = if alignment_needs_binding {
        update_active_profile(ctx, |profile| {
            if let Some(alignment) = profile.camera_alignment.as_mut() {
                alignment.image_width_px = Some(frame.width_px);
                alignment.image_height_px = Some(frame.height_px);
            }
            if let Some(camera_id) = profile.selected_camera_id.clone() {
                let name = profile.selected_camera_name.clone();
                let cal = profile.camera_calibration.clone();
                let align = profile.camera_alignment.clone();
                sync_camera_config_entry(profile, &camera_id, name, cal, align);
            }
            Ok(())
        })?
    } else {
        if has_saved_mapping
            && !dimensions_match
            && let Some((expected_width_px, expected_height_px)) = saved_mapping_expected_dimensions(
                profile.camera_alignment.as_ref(),
                profile.camera_calibration.as_ref(),
            )
        {
            ctx.emit_event(
                "camera.frame.dimension_mismatch",
                json!({
                    "profile_id": profile.id,
                    "camera_id": profile.selected_camera_id.clone(),
                    "frame_width_px": frame.width_px,
                    "frame_height_px": frame.height_px,
                    "expected_width_px": expected_width_px,
                    "expected_height_px": expected_height_px,
                }),
            );
        }
        profile.clone()
    };

    let mut runtime = runtime_for_profile(ctx, profile.id)?;
    runtime.overlay_visible = true;
    runtime.overlay_adjust_mode = false;
    runtime.draft_dirty = false;
    if has_saved_mapping && dimensions_match {
        runtime.draft_overlay_transform = None;
        runtime.draft_base_transform = None;
    } else {
        let (bed_width, bed_height) = overlay_workspace_dims(ctx, &profile);
        let fitted =
            fit_camera_overlay_to_bed(frame.width_px, frame.height_px, bed_width, bed_height);
        runtime.draft_overlay_transform = Some(fitted.clone());
        runtime.draft_base_transform = Some(fitted);
    }
    set_runtime_for_profile(ctx, profile.id, runtime)?;
    Ok(())
}

fn remember_capture_artifact(
    ctx: &ServiceContext,
    artifact: CameraArtifactInfo,
) -> ServiceResult<()> {
    let mut guard = ctx
        .camera_latest_capture_artifact
        .lock()
        .map_err(|e| lock_err("camera_latest_capture_artifact", e))?;
    *guard = Some(artifact);
    Ok(())
}

pub fn remember_render_artifact(
    ctx: &ServiceContext,
    artifact: CameraArtifactInfo,
) -> ServiceResult<()> {
    let mut guard = ctx
        .camera_latest_render_artifact
        .lock()
        .map_err(|e| lock_err("camera_latest_render_artifact", e))?;
    *guard = Some(artifact);
    Ok(())
}

pub fn list_devices(ctx: &ServiceContext) -> ServiceResult<Vec<CameraDeviceInfo>> {
    let devices = current_devices(ctx)?;
    let _ = reconcile_active_profile_camera_with_devices(ctx, &devices);
    ctx.emit_event(
        "camera.devices.updated",
        json!({
            "count": devices.len(),
            "devices": devices,
        }),
    );
    Ok(devices)
}

pub fn select_camera(
    ctx: &ServiceContext,
    camera_id: Option<String>,
) -> ServiceResult<Option<String>> {
    let selected = match camera_id {
        Some(camera_id) => {
            let profile = set_selected_camera_id(ctx, camera_id)?;
            ctx.emit_event(
                "camera.devices.updated",
                json!({
                    "selected_camera_id": profile.selected_camera_id,
                }),
            );
            profile.selected_camera_id
        }
        None => {
            let _ = reconcile_active_profile_camera(ctx)?;
            let previous_profile = active_profile(ctx)?;
            let selection_changed = previous_profile.selected_camera_id.is_some();
            let profile = update_active_profile(ctx, |profile| {
                if let Some(old_id) = profile.selected_camera_id.clone()
                    && (profile.camera_calibration.is_some() || profile.camera_alignment.is_some())
                {
                    let old_name = profile.selected_camera_name.clone();
                    let old_cal = profile.camera_calibration.clone();
                    let old_align = profile.camera_alignment.clone();
                    sync_camera_config_entry(profile, &old_id, old_name, old_cal, old_align);
                }
                profile.selected_camera_id = None;
                profile.selected_camera_name = None;
                profile.camera_calibration = None;
                profile.camera_alignment = None;
                Ok(())
            })?;
            if selection_changed {
                clear_cached_camera_state_for_profile(ctx, profile.id)?;
            }
            ctx.emit_event(
                "camera.devices.updated",
                json!({
                    "selected_camera_id": profile.selected_camera_id,
                }),
            );
            profile.selected_camera_id
        }
    };
    Ok(selected)
}

pub fn set_network_camera_url(
    ctx: &ServiceContext,
    url: Option<String>,
    select: bool,
) -> ServiceResult<Option<CameraDeviceInfo>> {
    let trimmed = url
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());

    let Some(raw_url) = trimmed else {
        let previous = active_profile(ctx)?;
        let was_network_selected = previous
            .selected_camera_id
            .as_deref()
            .is_some_and(|id| id.starts_with(camera_backend::NETWORK_CAMERA_PREFIX));
        let profile = update_active_profile(ctx, |profile| {
            profile.network_camera_url = None;
            if let Some(old_id) = profile.selected_camera_id.clone()
                && old_id.starts_with(camera_backend::NETWORK_CAMERA_PREFIX)
            {
                if profile.camera_calibration.is_some() || profile.camera_alignment.is_some() {
                    let old_name = profile.selected_camera_name.clone();
                    let old_cal = profile.camera_calibration.clone();
                    let old_align = profile.camera_alignment.clone();
                    sync_camera_config_entry(profile, &old_id, old_name, old_cal, old_align);
                }
                profile.selected_camera_id = None;
                profile.selected_camera_name = None;
                profile.camera_calibration = None;
                profile.camera_alignment = None;
            }
            Ok(())
        })?;
        if was_network_selected {
            clear_cached_camera_state_for_profile(ctx, profile.id)?;
        }
        let devices = current_devices(ctx)?;
        ctx.emit_event(
            "camera.devices.updated",
            json!({
                "count": devices.len(),
                "devices": devices,
                "selected_camera_id": profile.selected_camera_id,
            }),
        );
        return Ok(None);
    };

    let validated = camera_backend::validate_network_camera_url(raw_url)
        .map_err(ServiceError::invalid_input)?;
    let device = camera_backend::network_camera_device_info(&validated)
        .map_err(ServiceError::invalid_input)?;
    let previous = active_profile(ctx)?;
    let previous_was_network = previous
        .selected_camera_id
        .as_deref()
        .is_some_and(|id| id.starts_with(camera_backend::NETWORK_CAMERA_PREFIX));
    let mut profile = update_active_profile(ctx, |profile| {
        profile.network_camera_url = Some(validated.clone());
        Ok(())
    })?;
    if select || previous_was_network {
        profile = set_selected_camera_id(ctx, device.camera_id.clone())?;
    }
    let devices = current_devices(ctx)?;
    ctx.emit_event(
        "camera.devices.updated",
        json!({
            "count": devices.len(),
            "devices": devices,
            "selected_camera_id": profile.selected_camera_id,
        }),
    );
    Ok(Some(device))
}

pub fn test_network_camera_url(url: String) -> ServiceResult<NetworkCameraProbeResult> {
    let validated =
        camera_backend::validate_network_camera_url(&url).map_err(ServiceError::invalid_input)?;
    let frame = camera_backend::fetch_network_frame(&validated).map_err(|error| {
        tracing::warn!(%error, "Network camera test failed");
        ServiceError::machine(error)
    })?;
    Ok(NetworkCameraProbeResult {
        width_px: frame.width_px,
        height_px: frame.height_px,
        media_type: frame.media_type.to_string(),
    })
}

pub fn get_camera_calibration(
    ctx: &ServiceContext,
    camera_id: Option<String>,
) -> ServiceResult<Option<beambench_common::CameraCalibration>> {
    let _ = reconcile_active_profile_camera(ctx);
    let profile = match active_profile(ctx) {
        Ok(p) => p,
        Err(_) => return Ok(None),
    };
    let Some(selected_camera_id) = profile.selected_camera_id.clone() else {
        return Ok(None);
    };
    if let Some(camera_id) = camera_id {
        let resolved_id = ensure_device(ctx, &camera_id)
            .map(|d| d.camera_id)
            .unwrap_or(camera_id);
        if resolved_id != selected_camera_id {
            return Ok(None);
        }
    }
    Ok(profile.camera_calibration)
}

pub fn solve_camera_calibration(
    ctx: &ServiceContext,
    input: CameraCalibrationInput,
) -> ServiceResult<CalibrationSolveResult> {
    let device = ensure_device(ctx, &input.camera_id)?;
    let result =
        camera_backend::solve_calibration(&input.points).map_err(ServiceError::invalid_input)?;
    validate_camera_calibration(&result.calibration)?;
    let profile = set_selected_camera_id(ctx, device.camera_id.clone())?;
    ctx.emit_event(
        "camera.calibration.solved",
        json!({
            "camera_id": device.camera_id,
            "profile_id": profile.id,
            "quality_score": result.calibration.quality_score,
            "point_count": result.point_count,
        }),
    );
    Ok(result)
}

pub fn save_camera_calibration(
    ctx: &ServiceContext,
    input: SaveCameraCalibrationInput,
) -> ServiceResult<beambench_common::CameraCalibration> {
    let devices = current_devices(ctx)?;
    reconcile_active_profile_camera_with_devices(ctx, &devices)?;
    let device = ensure_device_in(ctx, &input.camera_id, &devices)?;
    let canonical_id = device.camera_id.clone();
    validate_camera_calibration(&input.calibration)?;
    let previous_profile = active_profile(ctx)?;
    let selection_changed =
        previous_profile.selected_camera_id.as_deref() != Some(canonical_id.as_str());
    if !selection_changed
        && let Some(frame) = current_frame_for_profile(ctx, previous_profile.id)?
        && (frame.width_px != input.calibration.image_width_px
            || frame.height_px != input.calibration.image_height_px)
    {
        return Err(ServiceError::invalid_input(format!(
            "Camera calibration dimensions {}x{} do not match the current frame {}x{}",
            input.calibration.image_width_px,
            input.calibration.image_height_px,
            frame.width_px,
            frame.height_px
        )));
    }
    let profile = update_active_profile(ctx, |profile| {
        if selection_changed {
            if let Some(old_id) = profile.selected_camera_id.clone()
                && (profile.camera_calibration.is_some() || profile.camera_alignment.is_some())
            {
                let old_name = profile.selected_camera_name.clone();
                let old_cal = profile.camera_calibration.clone();
                let old_align = profile.camera_alignment.clone();
                sync_camera_config_entry(profile, &old_id, old_name, old_cal, old_align);
            }
            profile.camera_alignment = restore_camera_config(
                &mut profile.camera_configs,
                &canonical_id,
                profile.firmware_type == "bsl",
                &devices,
            )
            .and_then(|cfg| cfg.alignment);
        }
        profile.selected_camera_id = Some(canonical_id.clone());
        profile.selected_camera_name = Some(device.display_name.clone());
        profile.camera_calibration = Some(input.calibration.clone());
        let align = profile.camera_alignment.clone();
        sync_camera_config_entry(
            profile,
            &canonical_id,
            Some(device.display_name.clone()),
            Some(input.calibration.clone()),
            align,
        );
        Ok(())
    })?;
    if selection_changed {
        clear_frame_for_profile(ctx, profile.id)?;
    }
    mutate_runtime_for_profile(ctx, profile.id, |runtime| {
        runtime.overlay_visible = true;
        runtime.draft_overlay_transform = None;
        runtime.draft_base_transform = None;
        runtime.draft_dirty = false;
        runtime.overlay_adjust_mode = false;
    })?;
    ctx.emit_event(
        "camera.calibration.saved",
        json!({
            "camera_id": canonical_id,
            "profile_id": profile.id,
            "quality_score": input.calibration.quality_score,
        }),
    );
    Ok(input.calibration)
}

pub fn reset_camera_calibration(
    ctx: &ServiceContext,
    camera_id: Option<String>,
) -> ServiceResult<()> {
    let (_, camera_id) = current_profile_and_camera_id(ctx, camera_id)?;
    let profile = update_active_profile(ctx, |profile| {
        profile.camera_calibration = None;
        let name = profile.selected_camera_name.clone();
        let align = profile.camera_alignment.clone();
        sync_camera_config_entry(profile, &camera_id, name, None, align);
        Ok(())
    })?;
    let frame = current_frame_for_profile(ctx, profile.id)?;
    mutate_runtime_for_profile(ctx, profile.id, |runtime| {
        runtime.draft_dirty = false;
        runtime.overlay_adjust_mode = false;
        if profile.camera_alignment.is_none() {
            if let Some(frame) = frame.as_ref() {
                let (bed_width, bed_height) = overlay_workspace_dims(ctx, &profile);
                let fitted = fit_camera_overlay_to_bed(
                    frame.width_px,
                    frame.height_px,
                    bed_width,
                    bed_height,
                );
                runtime.draft_overlay_transform = Some(fitted.clone());
                runtime.draft_base_transform = Some(fitted);
            } else {
                runtime.draft_overlay_transform = None;
                runtime.draft_base_transform = None;
            }
        }
    })?;
    ctx.emit_event(
        "camera.calibration.reset",
        json!({
            "camera_id": camera_id,
            "profile_id": profile.id,
        }),
    );
    Ok(())
}

pub fn get_camera_alignment(ctx: &ServiceContext) -> ServiceResult<Option<CameraAlignment>> {
    let _ = reconcile_active_profile_camera(ctx);
    let profile = match active_profile(ctx) {
        Ok(p) => p,
        Err(_) => return Ok(None),
    };
    Ok(profile.camera_alignment)
}

pub fn solve_camera_alignment(
    ctx: &ServiceContext,
    input: CameraAlignmentInput,
) -> ServiceResult<CameraAlignment> {
    let (profile, camera_id) = current_profile_and_camera_id(ctx, input.camera_id)?;
    let dimensions = camera_dimensions_for_profile(ctx, &profile, &camera_id)?;
    let dims = if input.physical_bed {
        if profile.firmware_type != "bsl" || profile.rotary_enabled {
            return Err(ServiceError::invalid_input(
                "This camera alignment requires a flat bed",
            ));
        }
        (profile.bed_width_mm, profile.bed_height_mm)
    } else {
        active_workspace_dims(ctx, &profile)
    };
    let (workspace_width_mm, workspace_height_mm) = dims;
    let mut alignment = if input.points.points.len() >= 4
        && let Some((width_px, height_px)) = dimensions
        && workspace_width_mm > 0.0
        && workspace_height_mm > 0.0
    {
        let lens = if profile.firmware_type == "bsl" {
            let device = ensure_device(ctx, &camera_id)?;
            bsl_lens::for_capture(
                &profile,
                &camera_id,
                &device.display_name,
                (width_px, height_px),
            )?
        } else {
            None
        };
        camera_backend::solve_warped_alignment_with_lens(
            &input.points,
            width_px,
            height_px,
            workspace_width_mm,
            workspace_height_mm,
            lens.map(beambench_common::camera::LensModel::Pinhole),
        )
        .map_err(ServiceError::invalid_input)?
    } else {
        camera_backend::solve_alignment(&input.points).map_err(ServiceError::invalid_input)?
    };
    if let Some((width_px, height_px)) = dimensions {
        alignment.image_width_px = Some(width_px);
        alignment.image_height_px = Some(height_px);
    }
    alignment.centered_bed_mm = input.physical_bed.then_some([dims.0, dims.1]);
    validate_camera_alignment(&alignment)?;
    ctx.emit_event(
        "camera.alignment.solved",
        json!({
            "camera_id": camera_id,
            "profile_id": profile.id,
            "quality_score": alignment.quality_score,
            "point_count": input.points.points.len(),
        }),
    );
    Ok(alignment)
}

pub fn save_camera_alignment(
    ctx: &ServiceContext,
    camera_id: Option<String>,
    mut alignment: CameraAlignment,
) -> ServiceResult<CameraAlignment> {
    validate_camera_alignment(&alignment)?;
    let (profile, camera_id) = current_profile_and_camera_id(ctx, camera_id)?;
    if let Some((width_px, height_px)) = camera_dimensions_for_profile(ctx, &profile, &camera_id)? {
        if let (Some(saved_width), Some(saved_height)) =
            (alignment.image_width_px, alignment.image_height_px)
            && (saved_width != width_px || saved_height != height_px)
        {
            return Err(ServiceError::invalid_input(format!(
                "Camera alignment dimensions {saved_width}x{saved_height} do not match the current frame {width_px}x{height_px}"
            )));
        }
        alignment.image_width_px = Some(width_px);
        alignment.image_height_px = Some(height_px);
    }
    // Verify shows the board. Save the fixed camera at bare-bed zero in
    // one operation, with the original measurement available for later jobs.
    if alignment.source == CameraAlignmentSource::Pattern
        && let Some(fit) = alignment.pattern_fit.as_ref()
        && fit.calibration_thickness_mm != 0.0
    {
        alignment = redraw_pattern(ctx, &profile, &alignment, fit.surface_height_mm)?;
    }
    validate_camera_alignment(&alignment)?;
    store_alignment(ctx, &profile, &camera_id, alignment)
}

fn store_alignment(
    ctx: &ServiceContext,
    profile: &beambench_core::MachineProfile,
    camera_id: &str,
    alignment: CameraAlignment,
) -> ServiceResult<CameraAlignment> {
    update_active_profile(ctx, |profile| {
        profile.camera_alignment = Some(alignment.clone());
        let name = profile.selected_camera_name.clone();
        let cal = profile.camera_calibration.clone();
        sync_camera_config_entry(profile, camera_id, name, cal, Some(alignment.clone()));
        Ok(())
    })?;
    mutate_runtime_for_profile(ctx, profile.id, |runtime| {
        runtime.overlay_visible = true;
        runtime.draft_overlay_transform = None;
        runtime.draft_base_transform = None;
        runtime.draft_dirty = false;
        runtime.overlay_adjust_mode = false;
    })?;
    ctx.emit_event(
        "camera.alignment.saved",
        json!({
            "camera_id": camera_id,
            "profile_id": profile.id,
            "quality_score": alignment.quality_score,
        }),
    );
    Ok(alignment)
}

/// Save an alignment that was measured in the camera's own picture size. A
/// kept picture or calibration of another size no longer applies and is
/// dropped, so the next picture is taken in the measured size.
pub(crate) fn save_measured_alignment(
    ctx: &ServiceContext,
    camera_id: String,
    alignment: CameraAlignment,
) -> ServiceResult<CameraAlignment> {
    validate_camera_alignment(&alignment)?;
    let (profile, camera_id) = current_profile_and_camera_id(ctx, Some(camera_id))?;
    let size = (alignment.image_width_px, alignment.image_height_px);
    if current_frame_for_profile(ctx, profile.id)?
        .is_some_and(|frame| (Some(frame.width_px), Some(frame.height_px)) != size)
    {
        clear_frame_for_profile(ctx, profile.id)?;
    }
    update_active_profile(ctx, |profile| {
        if profile
            .camera_calibration
            .as_ref()
            .is_some_and(|saved| (Some(saved.image_width_px), Some(saved.image_height_px)) != size)
        {
            profile.camera_calibration = None;
        }
        Ok(())
    })?;
    store_alignment(ctx, &profile, &camera_id, alignment)
}

pub const THICKNESS_NEEDS_PATTERN: &str = "[camera_thickness_needs_pattern] Material thickness needs a camera line-up made with Laser a pattern.";
pub const THICKNESS_TOO_THICK: &str =
    "[camera_thickness_too_thick] That is too thick for this camera line-up.";

/// Redraw the saved pattern line-up for material `thickness_mm` thick: the
/// camera then shows the top of the material where the laser will mark it.
/// The measured camera is kept, so any other thickness, or none, can follow.
pub fn set_camera_material_thickness(
    ctx: &ServiceContext,
    thickness_mm: f64,
) -> ServiceResult<CameraAlignment> {
    let _ = reconcile_active_profile_camera(ctx)?;
    let profile = active_profile(ctx)?;
    let camera_id = profile
        .selected_camera_id
        .clone()
        .ok_or_else(|| ServiceError::invalid_state("No camera selected on the active profile"))?;
    let saved = profile
        .camera_alignment
        .as_ref()
        .filter(|alignment| alignment.pattern_fit.is_some())
        .ok_or_else(|| ServiceError::invalid_state(THICKNESS_NEEDS_PATTERN))?;
    let alignment = redraw_pattern(ctx, &profile, saved, thickness_mm)?;
    validate_camera_alignment(&alignment)
        .map_err(|_| ServiceError::invalid_input(THICKNESS_TOO_THICK))?;
    store_alignment(ctx, &profile, &camera_id, alignment)
}

fn redraw_pattern(
    ctx: &ServiceContext,
    profile: &beambench_core::MachineProfile,
    saved: &CameraAlignment,
    thickness_mm: f64,
) -> ServiceResult<CameraAlignment> {
    // The line-up was solved in the field on a centred-field laser, and in
    // the work area on any other. A drawing opened since may be smaller than
    // the area the pattern covered, so never solve in less than that.
    let workspace = match saved.centered_bed_mm {
        Some([width, height]) => (width, height),
        None => ctx
            .project
            .lock()
            .map_err(|e| lock_err("project", e))?
            .as_ref()
            .map(|project| {
                (
                    project.workspace.bed_width_mm,
                    project.workspace.bed_height_mm,
                )
            })
            .unwrap_or((profile.bed_width_mm, profile.bed_height_mm)),
    };
    let workspace = saved
        .pattern_fit
        .as_ref()
        .map(|fit| fit.measured_area_mm)
        .map_or(workspace, |[x, y, width, height]| {
            (workspace.0.max(x + width), workspace.1.max(y + height))
        });
    camera_backend::pattern_alignment::alignment_at_height(saved, thickness_mm, workspace).map_err(
        |reason| {
            tracing::warn!(thickness_mm, %reason, "Camera material thickness refused");
            ServiceError::invalid_input(THICKNESS_TOO_THICK)
        },
    )
}

pub fn reset_camera_alignment(
    ctx: &ServiceContext,
    camera_id: Option<String>,
) -> ServiceResult<()> {
    let (_, camera_id) = current_profile_and_camera_id(ctx, camera_id)?;
    let profile = update_active_profile(ctx, |profile| {
        profile.camera_alignment = None;
        let name = profile.selected_camera_name.clone();
        let cal = profile.camera_calibration.clone();
        sync_camera_config_entry(profile, &camera_id, name, cal, None);
        Ok(())
    })?;
    let frame = current_frame_for_profile(ctx, profile.id)?;
    mutate_runtime_for_profile(ctx, profile.id, |runtime| {
        runtime.draft_dirty = false;
        runtime.overlay_adjust_mode = false;
        if let Some(frame) = frame.as_ref() {
            let (bed_width, bed_height) = overlay_workspace_dims(ctx, &profile);
            let fitted =
                fit_camera_overlay_to_bed(frame.width_px, frame.height_px, bed_width, bed_height);
            runtime.draft_overlay_transform = Some(fitted.clone());
            runtime.draft_base_transform = Some(fitted);
        } else {
            runtime.draft_overlay_transform = None;
            runtime.draft_base_transform = None;
        }
    })?;
    ctx.emit_event(
        "camera.alignment.reset",
        json!({
            "camera_id": camera_id,
            "profile_id": profile.id,
        }),
    );
    Ok(())
}

/// Bind a live feed to the selected camera. Never follow a selection change
/// into another profile, or replace the saved alignment/last captured still.
pub fn stream_camera(
    ctx: &ServiceContext,
    mut consume: impl FnMut(image::RgbImage, bool) -> Result<bool, String>,
) -> ServiceResult<()> {
    let (profile, camera_id) = current_profile_and_camera_id(ctx, None)?;
    let device = ensure_device(ctx, &camera_id)?;
    let resolution = saved_mapping_expected_dimensions(
        profile.camera_alignment.as_ref(),
        profile.camera_calibration.as_ref(),
    )
    .filter(|&(w, h)| w > 0 && h > 0);
    camera_backend::stream_frames(
        &device,
        profile.network_camera_url.as_deref(),
        resolution,
        |image, push| {
            let same = {
                let settings = ctx.settings.lock().map_err(|e| e.to_string())?;
                settings.active_profile_id == Some(profile.id)
                    && settings.machine_profiles.iter().any(|p| {
                        p.id == profile.id
                            && p.selected_camera_id == profile.selected_camera_id
                            && p.network_camera_url == profile.network_camera_url
                    })
            };
            if !same {
                return Err("Camera or profile changed. Start a new stream.".into());
            }
            consume(image, push)
        },
    )
    .map_err(ServiceError::machine)
}

pub fn capture_camera_frame(
    ctx: &ServiceContext,
    camera_id: Option<String>,
) -> ServiceResult<CameraFrameHandle> {
    let (profile, camera_id) = current_profile_and_camera_id(ctx, camera_id)?;
    let device = ensure_device(ctx, &camera_id)?;
    let preferred_resolution = saved_mapping_expected_dimensions(
        profile.camera_alignment.as_ref(),
        profile.camera_calibration.as_ref(),
    )
    .filter(|&(w, h)| w > 0 && h > 0);
    let frame = if device.backend_kind == CameraBackendKind::NetworkHttp {
        let url = profile.network_camera_url.as_deref().ok_or_else(|| {
            ServiceError::invalid_state("No network camera URL configured on the active profile")
        })?;
        camera_backend::capture_network_frame(url).map_err(|error| {
            tracing::warn!(%error, "Network camera capture failed");
            ServiceError::machine(error)
        })?
    } else {
        camera_backend::capture_frame_for_device_with_resolution(&device, preferred_resolution)
            .map_err(|error| {
                tracing::warn!(%error, "Camera capture failed");
                ServiceError::machine(error)
            })?
    };
    store_frame_for_profile(ctx, profile.id, frame.clone())?;
    apply_capture_overlay_defaults(ctx, &profile, &frame)?;
    ctx.emit_event(
        "camera.frame.captured",
        json!({
            "camera_id": camera_id,
            "profile_id": profile.id,
            "frame": frame,
        }),
    );
    Ok(frame)
}

pub fn save_camera_frame_bytes(
    ctx: &ServiceContext,
    input: SaveCameraFrameBytesInput,
) -> ServiceResult<CameraFrameHandle> {
    let (profile, camera_id) = current_profile_and_camera_id(ctx, Some(input.camera_id.clone()))?;
    let _ = ensure_device(ctx, &camera_id)?;
    let (extension, expected_format) = frame_format(&input.media_type)?;
    let (width_px, height_px) = validate_camera_frame(&input, expected_format)?;

    let dir = frame_dir();
    std::fs::create_dir_all(&dir)
        .map_err(|e| ServiceError::machine(format!("Failed to create frame directory: {e}")))?;
    let handle_id = Uuid::new_v4().to_string();
    let file_path = dir.join(format!("{handle_id}.{extension}"));
    std::fs::write(&file_path, input.image_data)
        .map_err(|e| ServiceError::machine(format!("Failed to save camera frame: {e}")))?;

    let frame = CameraFrameHandle {
        handle_id,
        file_path: file_path.to_string_lossy().to_string(),
        width_px,
        height_px,
        media_type: input.media_type,
        captured_at: Utc::now().to_rfc3339(),
    };
    let frame = store_frame_for_profile(ctx, profile.id, frame)?;
    apply_capture_overlay_defaults(ctx, &profile, &frame)?;
    ctx.emit_event(
        "camera.frame.captured",
        json!({
            "camera_id": camera_id,
            "profile_id": profile.id,
            "frame": frame,
        }),
    );
    Ok(frame)
}

/// Persist a JPEG snapshot downloaded directly from a connected controller's built-in
/// camera (xTool V2, Aliencell Wi-Fi) into the active profile's camera frame handle so
/// Beam Bench's camera overlay and alignment workflow can display and align it without an
/// OS webcam device.
fn store_native_camera_jpeg(
    ctx: &ServiceContext,
    camera_id: &str,
    default_display_name: Option<&str>,
    source_label: &str,
    jpeg_bytes: Vec<u8>,
) -> ServiceResult<CameraFrameHandle> {
    let previous_profile = active_profile(ctx)?;
    let selection_changed = previous_profile.selected_camera_id.as_deref() != Some(camera_id);
    let fallback_name = default_display_name.unwrap_or(camera_id);
    let profile = if selection_changed {
        let updated = update_active_profile(ctx, |profile| {
            if let Some(old_id) = profile.selected_camera_id.clone()
                && (profile.camera_calibration.is_some() || profile.camera_alignment.is_some())
            {
                let old_name = profile.selected_camera_name.clone();
                let old_cal = profile.camera_calibration.clone();
                let old_align = profile.camera_alignment.clone();
                sync_camera_config_entry(profile, &old_id, old_name, old_cal, old_align);
            }
            profile.selected_camera_id = Some(camera_id.to_string());
            if let Some(restored) = profile.camera_configs.get(camera_id).cloned() {
                profile.selected_camera_name = restored
                    .display_name
                    .or_else(|| Some(fallback_name.to_string()));
                profile.camera_calibration = restored.calibration;
                profile.camera_alignment = restored.alignment;
            } else {
                profile.selected_camera_name = Some(fallback_name.to_string());
                profile.camera_calibration = None;
                profile.camera_alignment = None;
            }
            Ok(())
        })?;
        clear_cached_camera_state_for_profile(ctx, updated.id)?;
        updated
    } else {
        previous_profile
    };
    let (width_px, height_px) = image::ImageReader::with_format(
        std::io::Cursor::new(&jpeg_bytes),
        image::ImageFormat::Jpeg,
    )
    .into_dimensions()
    .map_err(|e| ServiceError::machine(format!("Invalid {source_label} camera JPEG: {e}")))?;
    let input = SaveCameraFrameBytesInput {
        camera_id: camera_id.to_string(),
        image_data: jpeg_bytes,
        width_px,
        height_px,
        media_type: "image/jpeg".to_string(),
    };
    let (extension, expected_format) = frame_format(&input.media_type)?;
    let (width_px, height_px) = validate_camera_frame(&input, expected_format)?;

    let dir = frame_dir();
    std::fs::create_dir_all(&dir)
        .map_err(|e| ServiceError::machine(format!("Failed to create frame directory: {e}")))?;
    let handle_id = Uuid::new_v4().to_string();
    let file_path = dir.join(format!("{handle_id}.{extension}"));
    std::fs::write(&file_path, input.image_data).map_err(|e| {
        ServiceError::machine(format!("Failed to save {source_label} camera frame: {e}"))
    })?;

    let frame = CameraFrameHandle {
        handle_id,
        file_path: file_path.to_string_lossy().to_string(),
        width_px,
        height_px,
        media_type: input.media_type,
        captured_at: Utc::now().to_rfc3339(),
    };
    let frame = store_frame_for_profile(ctx, profile.id, frame)?;
    apply_capture_overlay_defaults(ctx, &profile, &frame)?;
    ctx.emit_event(
        "camera.frame.captured",
        json!({
            "camera_id": camera_id,
            "profile_id": profile.id,
            "frame": frame,
        }),
    );
    Ok(frame)
}

/// Persist a JPEG snapshot downloaded directly from a connected xTool V2 camera
/// into the active profile's camera frame handle so Beam Bench's camera overlay
/// and alignment workflow can display and align it without an OS webcam device.
pub fn store_xtool_v2_camera_jpeg(
    ctx: &ServiceContext,
    camera_id: &str,
    jpeg_bytes: Vec<u8>,
) -> ServiceResult<CameraFrameHandle> {
    store_native_camera_jpeg(ctx, camera_id, None, "xTool V2", jpeg_bytes)
}

/// Persist a JPEG snapshot captured from a connected Aliencell Wi-Fi controller
/// into the active profile's camera frame cache for Beam Bench's camera overlay.
pub fn store_aliencell_camera_jpeg(
    ctx: &ServiceContext,
    camera_id: &str,
    jpeg_bytes: Vec<u8>,
) -> ServiceResult<CameraFrameHandle> {
    store_native_camera_jpeg(
        ctx,
        camera_id,
        Some("Aliencell Camera"),
        "Aliencell",
        jpeg_bytes,
    )
}

pub fn get_overlay_state(ctx: &ServiceContext) -> ServiceResult<CameraOverlayState> {
    let _ = reconcile_active_profile_camera(ctx);
    let profile = match active_profile(ctx) {
        Ok(p) => p,
        Err(_) => {
            return Ok(CameraOverlayState {
                centered_bed_mm: None,
                selected_camera_id: None,
                frame: None,
                calibration: None,
                alignment: None,
                overlay_ready: false,
            });
        }
    };
    let frame = if profile.selected_camera_id.is_some() {
        current_frame_for_profile(ctx, profile.id)?
    } else {
        None
    };
    let dimensions_match = frame.as_ref().is_some_and(|frame| {
        frame_matches_saved_mapping(
            frame,
            profile.camera_alignment.as_ref(),
            profile.camera_calibration.as_ref(),
        )
    });
    Ok(CameraOverlayState {
        centered_bed_mm: centered_camera_bed(&profile),
        selected_camera_id: profile.selected_camera_id.clone(),
        frame: frame.clone(),
        calibration: profile.camera_calibration.clone(),
        alignment: profile.camera_alignment.clone(),
        overlay_ready: profile.selected_camera_id.is_some()
            && frame.is_some()
            && (profile.camera_alignment.is_some() || profile.camera_calibration.is_some())
            && dimensions_match,
    })
}

pub fn get_camera_state(ctx: &ServiceContext) -> ServiceResult<CameraAgentState> {
    let overlay = get_overlay_state(ctx)?;
    let profile = active_profile(ctx).ok();
    let runtime = if let Some(profile) = profile.as_ref() {
        runtime_for_profile(ctx, profile.id)?
    } else {
        CameraOverlayRuntimeState::default()
    };
    let latest_capture = ctx
        .camera_latest_capture_artifact
        .lock()
        .map_err(|e| lock_err("camera_latest_capture_artifact", e))?
        .clone();
    let latest_render = ctx
        .camera_latest_render_artifact
        .lock()
        .map_err(|e| lock_err("camera_latest_render_artifact", e))?
        .clone();
    Ok(CameraAgentState {
        centered_bed_mm: overlay.centered_bed_mm,
        schema_version: CAMERA_AGENT_SCHEMA_VERSION,
        selected_camera_id: overlay.selected_camera_id.clone(),
        frame: overlay.frame.clone(),
        calibration: overlay.calibration.clone(),
        alignment: overlay.alignment.clone(),
        overlay_ready: overlay.overlay_ready,
        frontend_bridge_connected: ctx.camera_agent_bridge_connected.load(Ordering::Relaxed),
        display: display_state(&overlay, &runtime),
        latest_capture,
        latest_render,
    })
}

pub fn update_overlay_display(
    ctx: &ServiceContext,
    input: CameraOverlayDisplayUpdate,
) -> ServiceResult<CameraAgentState> {
    let profile = active_profile(ctx)?;
    let frame = current_frame_for_profile(ctx, profile.id)?;
    let saved_applies = saved_profile_transform(&profile).is_some()
        && frame.as_ref().is_none_or(|f| {
            frame_matches_saved_mapping(
                f,
                profile.camera_alignment.as_ref(),
                profile.camera_calibration.as_ref(),
            )
        });
    mutate_runtime_for_profile(ctx, profile.id, |runtime| {
        if let Some(visible) = input.overlay_visible {
            runtime.overlay_visible = visible;
        }
        if let Some(opacity) = input.overlay_opacity {
            runtime.overlay_opacity = opacity.clamp(0.0, 1.0);
        }
        if let Some(adjust_mode) = input.overlay_adjust_mode {
            runtime.overlay_adjust_mode = adjust_mode;
            if adjust_mode {
                runtime.overlay_visible = true;
            }
            if !adjust_mode && !runtime.draft_dirty && saved_applies {
                runtime.draft_overlay_transform = None;
                runtime.draft_base_transform = None;
            }
        }
    })?;
    get_camera_state(ctx)
}

pub fn fit_overlay_to_bed(ctx: &ServiceContext) -> ServiceResult<CameraAgentState> {
    let profile = active_profile(ctx)?;
    let frame = current_frame_for_profile(ctx, profile.id)?
        .ok_or_else(|| ServiceError::invalid_state("No camera frame to fit"))?;
    let (bed_width, bed_height) = overlay_workspace_dims(ctx, &profile);
    let (overlay_width_px, overlay_height_px) = effective_overlay_dimensions(&profile, &frame);
    let fitted =
        fit_camera_overlay_to_bed(overlay_width_px, overlay_height_px, bed_width, bed_height);
    let saved_applies = frame_matches_saved_mapping(
        &frame,
        profile.camera_alignment.as_ref(),
        profile.camera_calibration.as_ref(),
    );
    let saved_transform = saved_applies
        .then(|| saved_profile_transform(&profile))
        .flatten();
    mutate_runtime_for_profile(ctx, profile.id, |runtime| {
        runtime.overlay_visible = true;
        runtime.overlay_adjust_mode = true;
        runtime.draft_overlay_transform = Some(fitted.clone());
        runtime.draft_base_transform = saved_transform.clone().or(Some(fitted));
        runtime.draft_dirty = saved_transform.is_some();
    })?;
    get_camera_state(ctx)
}

pub fn discard_overlay_draft(ctx: &ServiceContext) -> ServiceResult<CameraAgentState> {
    let profile = active_profile(ctx)?;
    let frame = current_frame_for_profile(ctx, profile.id)?;
    let saved_applies = saved_profile_transform(&profile).is_some()
        && frame.as_ref().is_none_or(|f| {
            frame_matches_saved_mapping(
                f,
                profile.camera_alignment.as_ref(),
                profile.camera_calibration.as_ref(),
            )
        });
    mutate_runtime_for_profile(ctx, profile.id, |runtime| {
        runtime.overlay_adjust_mode = false;
        runtime.draft_dirty = false;
        if saved_applies {
            runtime.draft_overlay_transform = None;
            runtime.draft_base_transform = None;
        } else {
            runtime.draft_overlay_transform = runtime.draft_base_transform.clone();
        }
    })?;
    get_camera_state(ctx)
}

pub fn save_overlay_draft_alignment(ctx: &ServiceContext) -> ServiceResult<CameraAgentState> {
    let _ = reconcile_active_profile_camera(ctx)?;
    let profile = active_profile(ctx)?;
    let runtime = runtime_for_profile(ctx, profile.id)?;
    let transform = runtime
        .draft_overlay_transform
        .clone()
        .ok_or_else(|| ServiceError::invalid_state("No draft camera overlay transform to save"))?;
    let camera_id = profile
        .selected_camera_id
        .clone()
        .ok_or_else(|| ServiceError::invalid_state("No camera selected on the active profile"))?;
    let frame = current_frame_for_profile(ctx, profile.id)?;
    let saved_alignment = profile.camera_alignment.as_ref().filter(|alignment| {
        frame
            .as_ref()
            .is_none_or(|f| frame_matches_saved_mapping(f, Some(alignment), None))
    });
    let alignment = CameraAlignment {
        transform,
        image_warp: saved_alignment.and_then(|alignment| alignment.image_warp.clone()),
        image_width_px: saved_alignment.and_then(|alignment| alignment.image_width_px),
        image_height_px: saved_alignment.and_then(|alignment| alignment.image_height_px),
        rmse_mm: 0.0,
        quality_score: 1.0,
        solved_at: Utc::now().to_rfc3339(),
        centered_bed_mm: centered_camera_bed(&profile),
        source: CameraAlignmentSource::ManualAdjust,
        // The picture correction kept above still comes from the measured
        // camera, so the material thickness can still be changed or cleared.
        pattern_fit: saved_alignment.and_then(|alignment| alignment.pattern_fit.clone()),
    };
    save_camera_alignment(ctx, Some(camera_id), alignment)?;
    get_camera_state(ctx)
}

fn current_overlay_transform_for_edit(
    ctx: &ServiceContext,
    profile: &beambench_core::MachineProfile,
) -> ServiceResult<SimilarityTransform> {
    let overlay = get_overlay_state(ctx)?;
    let runtime = runtime_for_profile(ctx, profile.id)?;
    effective_transform(&overlay, &runtime)
        .ok_or_else(|| ServiceError::invalid_state("No camera overlay transform to edit"))
}

pub fn update_overlay_transform(
    ctx: &ServiceContext,
    input: CameraOverlayTransformCommand,
) -> ServiceResult<CameraAgentState> {
    let profile = active_profile(ctx)?;
    let frame = current_frame_for_profile(ctx, profile.id)?
        .ok_or_else(|| ServiceError::invalid_state("No camera frame to transform"))?;
    let (overlay_width_px, overlay_height_px) = effective_overlay_dimensions(&profile, &frame);
    let mut transform = current_overlay_transform_for_edit(ctx, &profile)?;
    if let Some(set) = input.set {
        if let Some(x) = set.x {
            transform.translation_x = x;
        }
        if let Some(y) = set.y {
            transform.translation_y = y;
        }
        if let Some(scale) = set.scale {
            transform.scale = scale.clamp(OVERLAY_MIN_SCALE, OVERLAY_MAX_SCALE);
        }
        if let Some(rotation_deg) = set.rotation_deg {
            transform.rotation_deg = rotation_deg;
        }
    }
    if let Some(nudge) = input.nudge {
        transform.translation_x += nudge.dx;
        transform.translation_y += nudge.dy;
    }
    if let Some(factor) = input.scale_factor {
        let next_scale = (transform.scale * factor).clamp(OVERLAY_MIN_SCALE, OVERLAY_MAX_SCALE);
        transform = transform_keeping_center(
            overlay_width_px,
            overlay_height_px,
            &transform,
            next_scale,
            transform.rotation_deg,
        );
    }
    if let Some(deg) = input.rotate_deg {
        transform = transform_keeping_center(
            overlay_width_px,
            overlay_height_px,
            &transform,
            transform.scale,
            transform.rotation_deg + deg,
        );
    }

    mutate_runtime_for_profile(ctx, profile.id, |runtime| {
        runtime.overlay_visible = true;
        runtime.draft_overlay_transform = Some(transform);
        runtime.draft_base_transform = runtime
            .draft_base_transform
            .clone()
            .or_else(|| saved_profile_transform(&profile));
        runtime.draft_dirty = true;
    })?;
    get_camera_state(ctx)
}

fn artifact_for_frame(
    frame: &CameraFrameHandle,
    output_path: Option<String>,
) -> ServiceResult<CameraArtifactInfo> {
    let temporary = output_path.is_none();
    let path = if let Some(output_path) = output_path {
        let output = std::path::PathBuf::from(output_path);
        if let Some(parent) = output.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(&frame.file_path, &output).map_err(|e| {
            ServiceError::persistence(format!("Failed to copy camera capture artifact: {e}"))
        })?;
        output.to_string_lossy().to_string()
    } else {
        frame.file_path.clone()
    };
    let bytes = std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
    Ok(CameraArtifactInfo {
        path,
        temporary,
        bytes,
    })
}

pub async fn capture_camera_agent(
    ctx: std::sync::Arc<ServiceContext>,
    input: CameraCaptureAgentInput,
) -> ServiceResult<CameraAgentState> {
    let (profile, camera_id) = current_profile_and_camera_id(&ctx, input.camera_id.clone())?;
    let device = ensure_device(&ctx, &camera_id)?;
    let frame = if device.backend_kind == beambench_common::CameraBackendKind::Native
        && !cfg!(target_os = "linux")
        && ctx.camera_agent_bridge_connected.load(Ordering::Relaxed)
    {
        request_app_assisted_capture(ctx.clone(), camera_id.clone()).await?
    } else {
        let ctx = ctx.clone();
        let camera_id = camera_id.clone();
        tokio::task::spawn_blocking(move || capture_camera_frame(&ctx, Some(camera_id)))
            .await
            .map_err(|error| {
                ServiceError::internal(format!("Camera capture task failed: {error}"))
            })??
    };
    let profile = active_profile(&ctx).unwrap_or(profile);
    apply_capture_overlay_defaults(&ctx, &profile, &frame)?;
    let artifact = artifact_for_frame(&frame, input.output_path)?;
    remember_capture_artifact(&ctx, artifact)?;
    get_camera_state(&ctx)
}

async fn request_app_assisted_capture(
    ctx: std::sync::Arc<ServiceContext>,
    camera_id: String,
) -> ServiceResult<CameraFrameHandle> {
    if !ctx.camera_agent_bridge_connected.load(Ordering::Relaxed) {
        return Err(ServiceError::invalid_state(
            "Beam Bench app must be running and open for browser camera capture",
        ));
    }
    let request_id = Uuid::new_v4().to_string();
    let (tx, rx) = tokio::sync::oneshot::channel();
    {
        let mut pending = ctx
            .pending_camera_capture_request
            .lock()
            .map_err(|e| lock_err("pending_camera_capture_request", e))?;
        if pending.is_some() {
            return Err(ServiceError::busy("Camera capture is already in progress"));
        }
        *pending = Some(PendingCameraCaptureRequest {
            request_id: request_id.clone(),
            tx,
        });
    }
    ctx.emit_event(
        "camera.capture.requested",
        json!({
            "request_id": request_id,
            "camera_id": camera_id,
        }),
    );
    match tokio::time::timeout(app_assist_timeout(), rx).await {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => Err(ServiceError::internal(
            "Camera capture request was cancelled",
        )),
        Err(_) => {
            clear_pending_capture_request(&ctx, &request_id);
            Err(ServiceError::invalid_state(
                "Timed out waiting for Beam Bench app camera capture",
            ))
        }
    }
}

fn clear_pending_capture_request(ctx: &ServiceContext, request_id: &str) {
    if let Ok(mut pending) = ctx.pending_camera_capture_request.lock()
        && pending
            .as_ref()
            .is_some_and(|request| request.request_id == request_id)
    {
        *pending = None;
    }
}

pub fn complete_camera_capture_request(
    ctx: &ServiceContext,
    request_id: String,
    frame: Option<CameraFrameHandle>,
    error: Option<String>,
) -> ServiceResult<()> {
    let pending = {
        let mut guard = ctx
            .pending_camera_capture_request
            .lock()
            .map_err(|e| lock_err("pending_camera_capture_request", e))?;
        let Some(pending) = guard.take() else {
            return Err(ServiceError::not_found("No pending camera capture request"));
        };
        if pending.request_id != request_id {
            *guard = Some(pending);
            return Err(ServiceError::not_found(
                "Camera capture request id does not match",
            ));
        }
        pending
    };
    let result = if let Some(error) = error {
        Err(ServiceError::machine(error))
    } else {
        frame.ok_or_else(|| ServiceError::invalid_input("Missing captured camera frame"))
    };
    let _ = pending.tx.send(result);
    Ok(())
}

pub fn set_camera_agent_bridge_connected(ctx: &ServiceContext, connected: bool) {
    ctx.camera_agent_bridge_connected
        .store(connected, Ordering::Relaxed);
    ctx.emit_event(
        "camera.agent_bridge.updated",
        json!({ "connected": connected }),
    );
}

pub async fn request_overlay_render(
    ctx: std::sync::Arc<ServiceContext>,
    input: CameraOverlayRenderRequest,
) -> ServiceResult<CameraOverlayRenderResult> {
    if !ctx.camera_agent_bridge_connected.load(Ordering::Relaxed) {
        return Err(ServiceError::invalid_state(
            "Beam Bench app must be running and open for camera overlay render",
        ));
    }
    let request_id = Uuid::new_v4().to_string();
    let (tx, rx) = tokio::sync::oneshot::channel();
    let state = get_camera_state(&ctx)?;
    let frame = state.frame.filter(|_| {
        state.display.overlay_visible
            && state.display.overlay_opacity > 0.
            && state.display.effective_transform.is_some()
    });
    let frame_id = frame.as_ref().map(|f| f.handle_id.clone());
    if input.frame_id.is_some() && input.frame_id != frame_id {
        return Err(ServiceError::invalid_state(
            "Requested frame unavailable, replaced or hidden. Check camera state and overlay visibility.",
        ));
    }
    let temporary = !input.keep;
    {
        let mut pending = ctx
            .pending_camera_overlay_render_request
            .lock()
            .map_err(|e| lock_err("pending_camera_overlay_render_request", e))?;
        if pending.is_some() {
            return Err(ServiceError::busy(
                "Camera overlay render is already in progress",
            ));
        }
        *pending = Some(PendingCameraOverlayRenderRequest {
            frame,
            request_id: request_id.clone(),
            view: input.view,
            temporary,
            tx,
        });
    }
    let options = CameraOverlayRenderOptions {
        frame_id,
        output_path: input.output_path.clone(),
        view: input.view,
        format: "png".to_string(),
    };
    ctx.emit_event(
        "camera.overlay.render.requested",
        json!({
            "request_id": request_id,
            "options": options,
        }),
    );
    let result = match tokio::time::timeout(app_assist_timeout(), rx).await {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => Err(ServiceError::internal(
            "Camera overlay render request was cancelled",
        )),
        Err(_) => {
            clear_pending_render_request(&ctx, &request_id);
            Err(ServiceError::invalid_state(
                "Timed out waiting for Beam Bench app camera overlay render",
            ))
        }
    }?;
    remember_render_artifact(
        &ctx,
        CameraArtifactInfo {
            path: result.path.clone(),
            temporary: result.temporary,
            bytes: result.bytes,
        },
    )?;
    Ok(result)
}

fn clear_pending_render_request(ctx: &ServiceContext, request_id: &str) {
    if let Ok(mut pending) = ctx.pending_camera_overlay_render_request.lock()
        && pending
            .as_ref()
            .is_some_and(|request| request.request_id == request_id)
    {
        *pending = None;
    }
}

pub fn complete_camera_overlay_render_request(
    ctx: &ServiceContext,
    request_id: String,
    path: Option<String>,
    error: Option<String>,
) -> ServiceResult<()> {
    let pending = {
        let mut guard = ctx
            .pending_camera_overlay_render_request
            .lock()
            .map_err(|e| lock_err("pending_camera_overlay_render_request", e))?;
        let Some(pending) = guard.take() else {
            return Err(ServiceError::not_found(
                "No pending camera overlay render request",
            ));
        };
        if pending.request_id != request_id {
            *guard = Some(pending);
            return Err(ServiceError::not_found(
                "Camera overlay render request id does not match",
            ));
        }
        pending
    };
    let result = if let Some(error) = error {
        Err(ServiceError::machine(error))
    } else {
        let path = path.ok_or_else(|| ServiceError::invalid_input("Missing render output path"))?;
        let bytes = std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
        Ok(CameraOverlayRenderResult {
            frame_id: pending.frame.as_ref().map(|f| f.handle_id.clone()),
            captured_at: pending.frame.map(|f| f.captured_at),
            schema_version: CAMERA_AGENT_SCHEMA_VERSION,
            path,
            view: pending.view,
            format: "png".to_string(),
            temporary: pending.temporary,
            bytes,
        })
    };
    let _ = pending.tx.send(result);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ServiceErrorCode;
    use beambench_common::{
        AlignmentPoint, CalibrationPoint, CameraAlignment, CameraAlignmentSource,
        CameraCalibration, CameraImageWarp, SimilarityTransform,
    };
    use beambench_core::{AppSettings, MachineProfile};

    fn ctx_with_active_profile() -> ServiceContext {
        let profile = MachineProfile {
            name: "Camera Test".to_string(),
            ..Default::default()
        };
        let profile_id = profile.id;
        let mut settings = AppSettings::default();
        settings.active_profile_id = Some(profile_id);
        settings.machine_profiles.push(profile);
        let ctx = ServiceContext::with_settings(settings);
        *ctx.camera_devices_override.lock().unwrap() = Some(vec![
            CameraDeviceInfo {
                camera_id: "cam-a".to_string(),
                display_name: "Camera A".to_string(),
                backend_kind: beambench_common::CameraBackendKind::MockSnapshot,
                available: true,
                width_px: 640,
                height_px: 480,
                status_text: "Ready".to_string(),
                legacy_camera_ids: Vec::new(),
            },
            CameraDeviceInfo {
                camera_id: "cam-b".to_string(),
                display_name: "Camera B".to_string(),
                backend_kind: beambench_common::CameraBackendKind::MockSnapshot,
                available: true,
                width_px: 800,
                height_px: 600,
                status_text: "Ready".to_string(),
                legacy_camera_ids: Vec::new(),
            },
        ]);
        ctx
    }

    fn test_alignment() -> CameraAlignment {
        CameraAlignment {
            transform: SimilarityTransform {
                scale: 0.2,
                rotation_deg: 0.0,
                translation_x: 10.0,
                translation_y: 20.0,
            },
            image_warp: None,
            image_width_px: Some(640),
            image_height_px: Some(480),
            rmse_mm: 0.1,
            quality_score: 0.97,
            solved_at: Utc::now().to_rfc3339(),
            centered_bed_mm: None,
            source: CameraAlignmentSource::SolvedPoints,
            pattern_fit: None,
        }
    }

    fn test_calibration() -> CameraCalibration {
        CameraCalibration {
            image_width_px: 640,
            image_height_px: 480,
            transform: SimilarityTransform {
                scale: 0.2,
                rotation_deg: 0.0,
                translation_x: 5.0,
                translation_y: 10.0,
            },
            rmse_px: 0.1,
            quality_score: 0.97,
            solved_at: Utc::now().to_rfc3339(),
        }
    }

    fn test_png(width_px: u32, height_px: u32) -> Vec<u8> {
        let image = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            width_px,
            height_px,
            image::Rgba([0, 0, 0, 255]),
        ));
        let mut bytes = std::io::Cursor::new(Vec::new());
        image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        bytes.into_inner()
    }

    struct AppAssistTimeoutGuard;

    impl Drop for AppAssistTimeoutGuard {
        fn drop(&mut self) {
            APP_ASSIST_TIMEOUT_OVERRIDE_MS.store(0, Ordering::Relaxed);
        }
    }

    fn use_app_assist_timeout_for_test(timeout: Duration) -> AppAssistTimeoutGuard {
        APP_ASSIST_TIMEOUT_OVERRIDE_MS.store(timeout.as_millis() as u64, Ordering::Relaxed);
        AppAssistTimeoutGuard
    }

    #[test]
    fn list_devices_returns_override() {
        let ctx = ctx_with_active_profile();
        let devices = list_devices(&ctx).unwrap();
        assert_eq!(devices.len(), 2);
    }

    #[test]
    fn capture_and_overlay_state_roundtrip() {
        let ctx = ctx_with_active_profile();
        select_camera(&ctx, Some("cam-a".to_string())).unwrap();
        let frame = capture_camera_frame(&ctx, None).unwrap();
        let overlay = get_overlay_state(&ctx).unwrap();
        assert_eq!(overlay.selected_camera_id.as_deref(), Some("cam-a"));
        assert_eq!(overlay.frame.unwrap().handle_id, frame.handle_id);
    }

    #[test]
    fn save_camera_frame_bytes_stores_overlay_state() {
        let ctx = ctx_with_active_profile();
        let frame = save_camera_frame_bytes(
            &ctx,
            SaveCameraFrameBytesInput {
                camera_id: "cam-a".to_string(),
                image_data: test_png(1, 1),
                width_px: 1,
                height_px: 1,
                media_type: "image/png".to_string(),
            },
        )
        .unwrap();

        let overlay = get_overlay_state(&ctx).unwrap();
        assert_eq!(overlay.selected_camera_id.as_deref(), Some("cam-a"));
        assert_eq!(overlay.frame.unwrap().handle_id, frame.handle_id);
    }

    #[test]
    fn a_few_replaced_pictures_stay_available_by_handle() {
        let ctx = ctx_with_active_profile();
        select_camera(&ctx, Some("cam-a".to_string())).unwrap();
        let profile_id = active_profile(&ctx).unwrap().id;
        // The current picture and the four it replaced.
        let frames: Vec<CameraFrameHandle> = (0..6)
            .map(|_| capture_camera_frame(&ctx, None).unwrap())
            .collect();
        let find =
            |frame: &CameraFrameHandle| frame_by_id(&ctx, profile_id, &frame.handle_id).unwrap();
        // The oldest was dropped and its file deleted; the rest are kept.
        assert_eq!(find(&frames[0]), None);
        assert!(!std::path::Path::new(&frames[0].file_path).exists());
        for frame in &frames[1..] {
            assert_eq!(find(frame).as_ref(), Some(frame));
            assert!(std::path::Path::new(&frame.file_path).exists());
        }
        // Another camera clears them all.
        select_camera(&ctx, Some("cam-b".to_string())).unwrap();
        for frame in &frames {
            assert_eq!(find(frame), None);
            assert!(!std::path::Path::new(&frame.file_path).exists());
        }
    }

    #[test]
    fn save_camera_frame_rejects_unsupported_media_type() {
        let ctx = ctx_with_active_profile();
        let err = save_camera_frame_bytes(
            &ctx,
            SaveCameraFrameBytesInput {
                camera_id: "cam-a".to_string(),
                image_data: vec![0],
                width_px: 1,
                height_px: 1,
                media_type: "image/gif".to_string(),
            },
        )
        .unwrap_err();

        assert_eq!(err.code, ServiceErrorCode::InvalidInput);
        assert_eq!(
            err.message,
            "Unsupported camera frame media type 'image/gif'"
        );
    }

    #[test]
    fn save_camera_frame_rejects_invalid_or_mismatched_image_data() {
        let ctx = ctx_with_active_profile();
        let invalid = save_camera_frame_bytes(
            &ctx,
            SaveCameraFrameBytesInput {
                camera_id: "cam-a".to_string(),
                image_data: vec![137, 80, 78, 71],
                width_px: 1,
                height_px: 1,
                media_type: "image/png".to_string(),
            },
        )
        .unwrap_err();
        assert_eq!(invalid.code, ServiceErrorCode::InvalidInput);

        let mut truncated_png = test_png(2, 2);
        truncated_png.truncate(33);
        let truncated = save_camera_frame_bytes(
            &ctx,
            SaveCameraFrameBytesInput {
                camera_id: "cam-a".to_string(),
                image_data: truncated_png,
                width_px: 2,
                height_px: 2,
                media_type: "image/png".to_string(),
            },
        )
        .unwrap_err();
        assert_eq!(truncated.code, ServiceErrorCode::InvalidInput);
        assert_eq!(truncated.message, "Camera frame could not be decoded");

        let mismatched = save_camera_frame_bytes(
            &ctx,
            SaveCameraFrameBytesInput {
                camera_id: "cam-a".to_string(),
                image_data: test_png(2, 3),
                width_px: 3,
                height_px: 2,
                media_type: "image/png".to_string(),
            },
        )
        .unwrap_err();
        assert_eq!(mismatched.code, ServiceErrorCode::InvalidInput);
        assert!(mismatched.message.contains("2x3"));
    }

    /// A pattern line-up for the 640 x 480 test camera, 400 mm over the
    /// middle of the profile's bed and looking straight down.
    fn pattern_alignment(ctx: &ServiceContext) -> CameraAlignment {
        use beambench_common::camera::{CameraPose, LensModel, PinholeLens};
        let profile = active_profile(ctx).unwrap();
        let bed = (profile.bed_width_mm, profile.bed_height_mm);
        let fit = camera_backend::camera_fit::CameraFit {
            lens: LensModel::Pinhole(PinholeLens {
                focal_px: [500.0, 500.0],
                center_px: [320.0, 240.0],
                distortion: [0.0; 5],
            }),
            // R = diag(1, -1, -1); the camera centre is over the bed middle.
            pose: CameraPose {
                rotation: [std::f64::consts::PI, 0.0, 0.0],
                translation_mm: [-bed.0 / 2.0, bed.1 / 2.0, 400.0],
            },
            typical_error_mm: 0.1,
            worst_error_mm: 0.3,
            dropped_points: 0,
        };
        let area = [bed.0 * 0.25, bed.1 * 0.25, bed.0 * 0.5, bed.1 * 0.5];
        camera_backend::pattern_alignment::alignment_from_fit(&fit, area, 81, (640, 480), bed)
            .unwrap()
    }

    #[test]
    fn material_thickness_starts_at_the_bare_bed_and_respects_the_camera_mount() {
        let ctx = ctx_with_active_profile();
        select_camera(&ctx, Some("cam-a".to_string())).unwrap();
        let mut board = pattern_alignment(&ctx);
        board.pattern_fit.as_mut().unwrap().calibration_thickness_mm = 12.7;
        let zero = save_camera_alignment(&ctx, None, board.clone()).unwrap();
        assert_ne!(zero.image_warp, board.image_warp);
        assert_eq!(zero.pattern_fit, board.pattern_fit);
        assert_eq!(get_camera_alignment(&ctx).unwrap(), Some(zero.clone()));
        let original = set_camera_material_thickness(&ctx, 12.7).unwrap();
        assert_eq!(original.image_warp, board.image_warp);
        assert_eq!(set_camera_material_thickness(&ctx, 0.0).unwrap(), zero);
        board
            .pattern_fit
            .as_mut()
            .unwrap()
            .constant_working_distance = Some(true);
        assert!(save_camera_alignment(&ctx, None, board.clone()).is_err());
        assert_eq!(get_camera_alignment(&ctx).unwrap(), Some(zero));
        board.pattern_fit.as_mut().unwrap().calibration_thickness_mm = 0.0;
        assert_eq!(
            save_camera_alignment(&ctx, None, board.clone()).unwrap(),
            board
        );
        assert!(set_camera_material_thickness(&ctx, 6.35).is_err());
        assert_eq!(get_camera_alignment(&ctx).unwrap(), Some(board));
    }

    #[test]
    fn material_thickness_redraws_and_saves_the_pattern_line_up() {
        let ctx = ctx_with_active_profile();
        select_camera(&ctx, Some("cam-a".to_string())).unwrap();
        let on_bed =
            save_camera_alignment(&ctx, Some("cam-a".to_string()), pattern_alignment(&ctx))
                .unwrap();

        let raised = set_camera_material_thickness(&ctx, 40.0).unwrap();
        assert_eq!(raised.pattern_fit.as_ref().unwrap().surface_height_mm, 40.0);
        assert_ne!(raised.image_warp, on_bed.image_warp);
        // Nearer the camera, each pixel covers less of the surface.
        assert_eq!(get_camera_alignment(&ctx).unwrap(), Some(raised));

        let back = set_camera_material_thickness(&ctx, 0.0).unwrap();
        assert_eq!(back.pattern_fit, on_bed.pattern_fit);
        let (a, b) = (back.transform, on_bed.transform);
        assert!((a.scale - b.scale).abs() < 1e-9);
        assert!((a.translation_x - b.translation_x).abs() < 1e-6);
        assert!((a.translation_y - b.translation_y).abs() < 1e-6);
    }

    #[test]
    fn material_thickness_can_still_be_cleared_after_the_overlay_is_nudged() {
        let ctx = ctx_with_active_profile();
        select_camera(&ctx, Some("cam-a".to_string())).unwrap();
        capture_camera_frame(&ctx, None).unwrap();
        save_camera_alignment(&ctx, Some("cam-a".to_string()), pattern_alignment(&ctx)).unwrap();
        let raised = set_camera_material_thickness(&ctx, 40.0).unwrap();

        let mut nudged = raised.transform.clone();
        nudged.translation_x += 0.5;
        let profile = active_profile(&ctx).unwrap();
        mutate_runtime_for_profile(&ctx, profile.id, |runtime| {
            runtime.draft_overlay_transform = Some(nudged.clone());
        })
        .unwrap();
        save_overlay_draft_alignment(&ctx).unwrap();
        let saved = get_camera_alignment(&ctx).unwrap().unwrap();
        assert_eq!(saved.source, CameraAlignmentSource::ManualAdjust);
        assert_eq!(saved.pattern_fit, raised.pattern_fit);

        let back = set_camera_material_thickness(&ctx, 0.0).unwrap();
        assert_eq!(back.pattern_fit.as_ref().unwrap().surface_height_mm, 0.0);
        // The redrawn correction replaces the nudge, and says so.
        assert_eq!(back.source, CameraAlignmentSource::Pattern);
    }

    #[test]
    fn material_thickness_is_refused_without_a_pattern_line_up_or_when_too_thick() {
        let ctx = ctx_with_active_profile();
        select_camera(&ctx, Some("cam-a".to_string())).unwrap();
        save_camera_alignment(&ctx, Some("cam-a".to_string()), test_alignment()).unwrap();
        let clicked = get_camera_alignment(&ctx).unwrap();
        let error = set_camera_material_thickness(&ctx, 10.0).unwrap_err();
        assert_eq!(error.message, THICKNESS_NEEDS_PATTERN);
        assert_eq!(get_camera_alignment(&ctx).unwrap(), clicked);

        save_camera_alignment(&ctx, Some("cam-a".to_string()), pattern_alignment(&ctx)).unwrap();
        let saved = get_camera_alignment(&ctx).unwrap();
        for refused in [-1.0, f64::NAN, 320.0, 1000.0] {
            let error = set_camera_material_thickness(&ctx, refused).unwrap_err();
            assert_eq!(error.message, THICKNESS_TOO_THICK, "{refused}");
        }
        assert_eq!(get_camera_alignment(&ctx).unwrap(), saved);
    }

    #[test]
    fn overlay_ready_requires_selected_frame_and_alignment() {
        let ctx = ctx_with_active_profile();
        select_camera(&ctx, Some("cam-a".to_string())).unwrap();
        assert!(!get_overlay_state(&ctx).unwrap().overlay_ready);

        capture_camera_frame(&ctx, None).unwrap();
        assert!(!get_overlay_state(&ctx).unwrap().overlay_ready);

        save_camera_alignment(&ctx, Some("cam-a".to_string()), test_alignment()).unwrap();
        assert!(get_overlay_state(&ctx).unwrap().overlay_ready);
    }

    #[test]
    fn saved_calibration_is_an_effective_overlay_transform() {
        let ctx = ctx_with_active_profile();
        select_camera(&ctx, Some("cam-a".to_string())).unwrap();
        capture_camera_frame(&ctx, None).unwrap();
        save_camera_calibration(
            &ctx,
            SaveCameraCalibrationInput {
                camera_id: "cam-a".to_string(),
                calibration: test_calibration(),
            },
        )
        .unwrap();

        let state = get_camera_state(&ctx).unwrap();
        assert!(state.overlay_ready);
        assert_eq!(
            state.display.effective_transform,
            Some(test_calibration().transform)
        );
    }

    #[test]
    fn fitted_draft_discards_back_to_saved_camera_mapping() {
        let ctx = ctx_with_active_profile();
        select_camera(&ctx, Some("cam-a".to_string())).unwrap();
        capture_camera_frame(&ctx, None).unwrap();
        let calibration = test_calibration();
        save_camera_calibration(
            &ctx,
            SaveCameraCalibrationInput {
                camera_id: "cam-a".to_string(),
                calibration: calibration.clone(),
            },
        )
        .unwrap();

        let fitted = fit_overlay_to_bed(&ctx).unwrap();
        assert!(fitted.display.draft_dirty);
        assert_eq!(
            fitted.display.draft_base_transform,
            Some(calibration.transform.clone())
        );

        let discarded = discard_overlay_draft(&ctx).unwrap();
        assert!(!discarded.display.draft_dirty);
        assert!(discarded.display.draft_overlay_transform.is_none());
        assert_eq!(
            discarded.display.effective_transform,
            Some(calibration.transform)
        );
    }

    #[test]
    fn direct_save_rejects_invalid_camera_transforms() {
        let ctx = ctx_with_active_profile();
        let mut calibration = test_calibration();
        calibration.transform.scale = 0.0;
        let calibration_error = save_camera_calibration(
            &ctx,
            SaveCameraCalibrationInput {
                camera_id: "cam-a".to_string(),
                calibration,
            },
        )
        .unwrap_err();
        assert_eq!(calibration_error.code, ServiceErrorCode::InvalidInput);

        let mut alignment = test_alignment();
        alignment.quality_score = 2.0;
        let alignment_error =
            save_camera_alignment(&ctx, Some("cam-a".to_string()), alignment).unwrap_err();
        assert_eq!(alignment_error.code, ServiceErrorCode::InvalidInput);
    }

    #[test]
    fn capture_at_new_resolution_preserves_saved_camera_mapping_and_emits_mismatch() {
        let ctx = ctx_with_active_profile();
        let mut events = ctx.events.subscribe();
        select_camera(&ctx, Some("cam-a".to_string())).unwrap();
        capture_camera_frame(&ctx, None).unwrap();
        let calibration = test_calibration();
        let alignment = test_alignment();
        save_camera_calibration(
            &ctx,
            SaveCameraCalibrationInput {
                camera_id: "cam-a".to_string(),
                calibration: calibration.clone(),
            },
        )
        .unwrap();
        save_camera_alignment(&ctx, Some("cam-a".to_string()), alignment.clone()).unwrap();
        while events.try_recv().is_ok() {}

        save_camera_frame_bytes(
            &ctx,
            SaveCameraFrameBytesInput {
                camera_id: "cam-a".to_string(),
                image_data: test_png(2, 2),
                width_px: 2,
                height_px: 2,
                media_type: "image/png".to_string(),
            },
        )
        .unwrap();

        let state = get_camera_state(&ctx).unwrap();
        assert_eq!(state.calibration, Some(calibration.clone()));
        assert_eq!(state.alignment, Some(alignment.clone()));
        assert!(!state.overlay_ready);
        assert_eq!(
            state.display.status,
            CameraOverlayStatus::PreviewFittedToBed
        );
        let expected_preview = fit_camera_overlay_to_bed(2, 2, 200.0, 200.0);
        assert_eq!(state.display.effective_transform, Some(expected_preview));

        let mut mismatch_event = None;
        while let Ok(raw) = events.try_recv() {
            let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap();
            if parsed["type"] == "camera.frame.dimension_mismatch" {
                mismatch_event = Some(parsed["payload"].clone());
            }
        }
        let payload = mismatch_event.expect("expected camera.frame.dimension_mismatch event");
        assert_eq!(payload["camera_id"], "cam-a");
        assert_eq!(payload["frame_width_px"], 2);
        assert_eq!(payload["frame_height_px"], 2);
        assert_eq!(payload["expected_width_px"], 640);
        assert_eq!(payload["expected_height_px"], 480);

        // Capturing again at the matching resolution restores SavedAlignment and overlay_ready.
        capture_camera_frame(&ctx, None).unwrap();
        let restored = get_camera_state(&ctx).unwrap();
        assert!(restored.overlay_ready);
        assert_eq!(restored.display.status, CameraOverlayStatus::SavedAlignment);
        assert_eq!(
            restored.display.effective_transform,
            Some(alignment.transform)
        );
    }

    #[test]
    fn capture_at_new_resolution_preserves_alignment_without_calibration() {
        let ctx = ctx_with_active_profile();
        select_camera(&ctx, Some("cam-a".to_string())).unwrap();
        let alignment = test_alignment();
        save_camera_alignment(&ctx, Some("cam-a".to_string()), alignment.clone()).unwrap();

        save_camera_frame_bytes(
            &ctx,
            SaveCameraFrameBytesInput {
                camera_id: "cam-a".to_string(),
                image_data: test_png(2, 2),
                width_px: 2,
                height_px: 2,
                media_type: "image/png".to_string(),
            },
        )
        .unwrap();

        let state = get_camera_state(&ctx).unwrap();
        assert_eq!(state.alignment, Some(alignment));
        assert!(!state.overlay_ready);
        assert_eq!(
            state.display.status,
            CameraOverlayStatus::PreviewFittedToBed
        );
        assert_eq!(
            state.display.effective_transform,
            Some(fit_camera_overlay_to_bed(2, 2, 200.0, 200.0))
        );
    }

    #[test]
    fn overlay_ready_false_for_partial_overlay_state_matrix() {
        let frame_without_alignment = ctx_with_active_profile();
        select_camera(&frame_without_alignment, Some("cam-a".to_string())).unwrap();
        capture_camera_frame(&frame_without_alignment, None).unwrap();
        assert!(
            !get_overlay_state(&frame_without_alignment)
                .unwrap()
                .overlay_ready
        );

        let frame_with_alignment_without_calibration = ctx_with_active_profile();
        select_camera(
            &frame_with_alignment_without_calibration,
            Some("cam-a".to_string()),
        )
        .unwrap();
        capture_camera_frame(&frame_with_alignment_without_calibration, None).unwrap();
        save_camera_alignment(
            &frame_with_alignment_without_calibration,
            Some("cam-a".to_string()),
            test_alignment(),
        )
        .unwrap();
        assert!(
            get_overlay_state(&frame_with_alignment_without_calibration)
                .unwrap()
                .overlay_ready
        );

        let alignment_without_frame = ctx_with_active_profile();
        select_camera(&alignment_without_frame, Some("cam-a".to_string())).unwrap();
        save_camera_alignment(
            &alignment_without_frame,
            Some("cam-a".to_string()),
            test_alignment(),
        )
        .unwrap();
        assert!(
            !get_overlay_state(&alignment_without_frame)
                .unwrap()
                .overlay_ready
        );
    }

    #[test]
    fn camera_state_creates_fit_preview_after_capture_without_alignment() {
        let ctx = ctx_with_active_profile();
        select_camera(&ctx, Some("cam-a".to_string())).unwrap();
        let frame = capture_camera_frame(&ctx, None).unwrap();

        let state = get_camera_state(&ctx).unwrap();

        assert_eq!(state.schema_version, CAMERA_AGENT_SCHEMA_VERSION);
        assert_eq!(
            state.display.status,
            CameraOverlayStatus::PreviewFittedToBed
        );
        assert!(state.display.overlay_visible);
        let draft = state.display.draft_overlay_transform.unwrap();
        let expected_scale = (200.0 / frame.width_px as f64).min(200.0 / frame.height_px as f64);
        assert!((draft.scale - expected_scale).abs() < 1e-9);
        assert_eq!(state.display.effective_transform, Some(draft));
    }

    #[test]
    fn bsl_manual_overlay_keeps_its_physical_bed_in_a_different_drawing() {
        let ctx = ctx_with_active_profile();
        update_active_profile(&ctx, |profile| {
            profile.firmware_type = "bsl".into();
            profile.bed_width_mm = 170.0;
            profile.bed_height_mm = 170.0;
            Ok(())
        })
        .unwrap();
        let mut drawing = beambench_core::Project::new("Large drawing");
        drawing.workspace.bed_width_mm = 400.0;
        drawing.workspace.bed_height_mm = 300.0;
        *ctx.project.lock().unwrap() = Some(drawing);
        select_camera(&ctx, Some("cam-a".into())).unwrap();
        let frame = capture_camera_frame(&ctx, None).unwrap();
        let fitted = fit_overlay_to_bed(&ctx).unwrap();
        let expected = fit_camera_overlay_to_bed(frame.width_px, frame.height_px, 170.0, 170.0);
        assert_eq!(fitted.display.effective_transform, Some(expected.clone()));
        let manual = save_overlay_draft_alignment(&ctx)
            .unwrap()
            .alignment
            .unwrap();
        assert_eq!(manual.centered_bed_mm, Some([170.0, 170.0]));
        assert_eq!(manual.transform, expected);

        // Older profiles saved drawing-relative coordinates without a field.
        save_camera_alignment(&ctx, Some("cam-a".into()), test_alignment()).unwrap();
        assert_eq!(get_overlay_state(&ctx).unwrap().centered_bed_mm, None);
        let fitted = fit_overlay_to_bed(&ctx).unwrap();
        let expected = fit_camera_overlay_to_bed(frame.width_px, frame.height_px, 400.0, 300.0);
        assert_eq!(fitted.display.effective_transform, Some(expected));
    }

    #[test]
    fn camera_state_reuses_saved_alignment_after_capture() {
        let ctx = ctx_with_active_profile();
        select_camera(&ctx, Some("cam-a".to_string())).unwrap();
        let alignment = test_alignment();
        save_camera_alignment(&ctx, Some("cam-a".to_string()), alignment.clone()).unwrap();

        capture_camera_frame(&ctx, None).unwrap();
        let state = get_camera_state(&ctx).unwrap();

        assert_eq!(state.display.status, CameraOverlayStatus::SavedAlignment);
        assert!(state.display.draft_overlay_transform.is_none());
        assert_eq!(state.display.effective_transform, Some(alignment.transform));
    }

    #[test]
    fn overlay_transform_patch_preserves_omitted_fields_and_clamps_scale() {
        let ctx = ctx_with_active_profile();
        select_camera(&ctx, Some("cam-a".to_string())).unwrap();
        capture_camera_frame(&ctx, None).unwrap();

        let state = update_overlay_transform(
            &ctx,
            CameraOverlayTransformCommand {
                set: Some(CameraOverlayTransformPatch {
                    x: None,
                    y: Some(12.0),
                    scale: Some(100.0),
                    rotation_deg: None,
                }),
                ..Default::default()
            },
        )
        .unwrap();
        let transform = state.display.draft_overlay_transform.unwrap();

        assert_eq!(transform.translation_y, 12.0);
        assert_eq!(transform.scale, OVERLAY_MAX_SCALE);
        assert_eq!(state.display.status, CameraOverlayStatus::UnsavedChanges);
    }

    #[test]
    fn dirty_draft_transform_becomes_effective_over_saved_alignment() {
        let ctx = ctx_with_active_profile();
        select_camera(&ctx, Some("cam-a".to_string())).unwrap();
        let alignment = test_alignment();
        save_camera_alignment(&ctx, Some("cam-a".to_string()), alignment.clone()).unwrap();
        capture_camera_frame(&ctx, None).unwrap();

        let state = update_overlay_transform(
            &ctx,
            CameraOverlayTransformCommand {
                nudge: Some(CameraOverlayNudge { dx: 15.0, dy: 0.0 }),
                ..Default::default()
            },
        )
        .unwrap();
        let draft = state.display.draft_overlay_transform.clone().unwrap();

        assert_eq!(state.display.status, CameraOverlayStatus::UnsavedChanges);
        assert_ne!(draft, alignment.transform);
        assert_eq!(state.display.effective_transform, Some(draft));
    }

    #[test]
    fn manual_overlay_adjustment_preserves_saved_image_correction() {
        let ctx = ctx_with_active_profile();
        select_camera(&ctx, Some("cam-a".to_string())).unwrap();
        let mut alignment = test_alignment();
        alignment.image_warp = Some(CameraImageWarp {
            output_width_px: 500,
            output_height_px: 400,
            homography: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            radial_coefficient: 0.2,
            pinhole_lens: None,
            fisheye_lens: None,
        });
        save_camera_alignment(&ctx, Some("cam-a".to_string()), alignment.clone()).unwrap();
        capture_camera_frame(&ctx, None).unwrap();

        update_overlay_transform(
            &ctx,
            CameraOverlayTransformCommand {
                nudge: Some(CameraOverlayNudge { dx: 2.0, dy: 3.0 }),
                ..Default::default()
            },
        )
        .unwrap();
        save_overlay_draft_alignment(&ctx).unwrap();

        let saved = get_camera_alignment(&ctx).unwrap().unwrap();
        assert_eq!(saved.image_warp, alignment.image_warp);
        assert_eq!(saved.image_width_px, Some(640));
        assert_eq!(saved.image_height_px, Some(480));
        assert_eq!(saved.source, CameraAlignmentSource::ManualAdjust);
    }

    #[tokio::test]
    async fn app_assisted_capture_requires_frontend_bridge() {
        let ctx = std::sync::Arc::new(ctx_with_active_profile());
        select_camera(&ctx, Some("cam-a".to_string())).unwrap();
        let err = request_app_assisted_capture(ctx, "cam-a".to_string())
            .await
            .unwrap_err();

        assert_eq!(err.code, ServiceErrorCode::InvalidState);
        assert!(err.message.contains("Beam Bench app must be running"));
    }

    #[tokio::test]
    async fn app_assisted_capture_returns_busy_when_request_is_in_flight() {
        let ctx = std::sync::Arc::new(ctx_with_active_profile());
        set_camera_agent_bridge_connected(&ctx, true);
        let (tx, _rx) = tokio::sync::oneshot::channel();
        *ctx.pending_camera_capture_request.lock().unwrap() = Some(PendingCameraCaptureRequest {
            request_id: "existing-capture".to_string(),
            tx,
        });

        let err = request_app_assisted_capture(ctx, "cam-a".to_string())
            .await
            .unwrap_err();

        assert_eq!(err.code, ServiceErrorCode::Busy);
        assert!(err.message.contains("already in progress"));
    }

    #[tokio::test]
    async fn app_assisted_render_returns_busy_when_request_is_in_flight() {
        let ctx = std::sync::Arc::new(ctx_with_active_profile());
        set_camera_agent_bridge_connected(&ctx, true);
        let (tx, _rx) = tokio::sync::oneshot::channel();
        *ctx.pending_camera_overlay_render_request.lock().unwrap() =
            Some(PendingCameraOverlayRenderRequest {
                frame: None,
                request_id: "existing-render".to_string(),
                view: CameraOverlayRenderView::Fit,
                temporary: true,
                tx,
            });

        let err = request_overlay_render(
            ctx,
            CameraOverlayRenderRequest {
                frame_id: None,
                output_path: std::env::temp_dir()
                    .join("beam-bench-render-busy-test.png")
                    .to_string_lossy()
                    .to_string(),
                view: CameraOverlayRenderView::Fit,
                keep: false,
            },
        )
        .await
        .unwrap_err();

        assert_eq!(err.code, ServiceErrorCode::Busy);
        assert!(err.message.contains("already in progress"));
    }

    #[tokio::test]
    async fn app_assisted_capture_timeout_clears_pending_request() {
        let _timeout = use_app_assist_timeout_for_test(Duration::from_millis(1));
        let ctx = std::sync::Arc::new(ctx_with_active_profile());
        set_camera_agent_bridge_connected(&ctx, true);

        let err = request_app_assisted_capture(ctx.clone(), "cam-a".to_string())
            .await
            .unwrap_err();

        assert_eq!(err.code, ServiceErrorCode::InvalidState);
        assert!(err.message.contains("Timed out waiting"));
        assert!(ctx.pending_camera_capture_request.lock().unwrap().is_none());
    }

    #[test]
    fn alignment_with_both_lens_kinds_is_rejected() {
        let mut alignment = test_alignment();
        alignment.image_warp = Some(CameraImageWarp {
            output_width_px: 500,
            output_height_px: 400,
            homography: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            radial_coefficient: 0.0,
            pinhole_lens: Some(beambench_common::camera::PinholeLens {
                focal_px: [500.0, 500.0],
                center_px: [320.0, 240.0],
                distortion: [0.0; 5],
            }),
            fisheye_lens: Some(beambench_common::camera::FisheyeLens {
                focal_px: [500.0, 500.0],
                center_px: [320.0, 240.0],
                distortion: [0.0; 4],
            }),
        });
        let err = validate_camera_alignment(&alignment).unwrap_err();
        assert!(err.to_string().contains("Conflicting camera lens models"));
    }

    #[test]
    fn alignment_with_fisheye_lens_is_accepted() {
        let mut alignment = test_alignment();
        alignment.image_warp = Some(CameraImageWarp {
            output_width_px: 500,
            output_height_px: 400,
            homography: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            radial_coefficient: 0.0,
            pinhole_lens: None,
            fisheye_lens: Some(beambench_common::camera::FisheyeLens {
                focal_px: [500.0, 500.0],
                center_px: [320.0, 240.0],
                distortion: [0.01, 0.0, 0.0, 0.0],
            }),
        });
        validate_camera_alignment(&alignment).unwrap();
    }

    #[test]
    fn switching_camera_clears_previous_frame() {
        let ctx = ctx_with_active_profile();
        select_camera(&ctx, Some("cam-a".to_string())).unwrap();
        capture_camera_frame(&ctx, None).unwrap();
        save_camera_calibration(
            &ctx,
            SaveCameraCalibrationInput {
                camera_id: "cam-a".to_string(),
                calibration: test_calibration(),
            },
        )
        .unwrap();
        save_camera_alignment(&ctx, Some("cam-a".to_string()), test_alignment()).unwrap();

        select_camera(&ctx, Some("cam-b".to_string())).unwrap();

        let overlay = get_overlay_state(&ctx).unwrap();
        assert_eq!(overlay.selected_camera_id.as_deref(), Some("cam-b"));
        assert!(overlay.frame.is_none());
        assert!(overlay.calibration.is_none());
        assert!(overlay.alignment.is_none());
        assert!(!overlay.overlay_ready);
    }

    #[test]
    fn clearing_camera_selection_clears_previous_frame() {
        let ctx = ctx_with_active_profile();
        select_camera(&ctx, Some("cam-a".to_string())).unwrap();
        capture_camera_frame(&ctx, None).unwrap();

        select_camera(&ctx, None).unwrap();

        let overlay = get_overlay_state(&ctx).unwrap();
        assert!(overlay.selected_camera_id.is_none());
        assert!(overlay.frame.is_none());
        assert!(!overlay.overlay_ready);
    }

    #[test]
    fn calibration_roundtrip_persists_on_profile() {
        let ctx = ctx_with_active_profile();
        let solved = solve_camera_calibration(
            &ctx,
            CameraCalibrationInput {
                camera_id: "cam-a".to_string(),
                points: CalibrationPointSet {
                    image_width_px: 100,
                    image_height_px: 100,
                    points: vec![
                        CalibrationPoint {
                            image_x: 0.0,
                            image_y: 0.0,
                            reference_x: 10.0,
                            reference_y: 20.0,
                        },
                        CalibrationPoint {
                            image_x: 10.0,
                            image_y: 0.0,
                            reference_x: 20.0,
                            reference_y: 20.0,
                        },
                        CalibrationPoint {
                            image_x: 0.0,
                            image_y: 10.0,
                            reference_x: 10.0,
                            reference_y: 30.0,
                        },
                    ],
                },
            },
        )
        .unwrap();
        save_camera_calibration(
            &ctx,
            SaveCameraCalibrationInput {
                camera_id: "cam-a".to_string(),
                calibration: solved.calibration.clone(),
            },
        )
        .unwrap();
        let loaded = get_camera_calibration(&ctx, Some("cam-a".to_string())).unwrap();
        assert!(loaded.is_some());
    }

    #[test]
    fn alignment_roundtrip_and_reset() {
        let ctx = ctx_with_active_profile();
        let alignment = solve_camera_alignment(
            &ctx,
            CameraAlignmentInput {
                physical_bed: false,
                camera_id: Some("cam-b".to_string()),
                points: AlignmentPointSet {
                    points: vec![
                        AlignmentPoint {
                            camera_x: 0.0,
                            camera_y: 0.0,
                            workspace_x_mm: 5.0,
                            workspace_y_mm: 8.0,
                        },
                        AlignmentPoint {
                            camera_x: 10.0,
                            camera_y: 0.0,
                            workspace_x_mm: 15.0,
                            workspace_y_mm: 8.0,
                        },
                        AlignmentPoint {
                            camera_x: 0.0,
                            camera_y: 10.0,
                            workspace_x_mm: 5.0,
                            workspace_y_mm: 18.0,
                        },
                    ],
                },
            },
        )
        .unwrap();
        save_camera_alignment(&ctx, Some("cam-b".to_string()), alignment).unwrap();
        assert!(get_camera_alignment(&ctx).unwrap().is_some());
        reset_camera_alignment(&ctx, Some("cam-b".to_string())).unwrap();
        assert!(get_camera_alignment(&ctx).unwrap().is_none());
    }

    #[test]
    fn four_point_alignment_uses_corrected_camera_path() {
        let ctx = ctx_with_active_profile();
        let alignment = solve_camera_alignment(
            &ctx,
            CameraAlignmentInput {
                physical_bed: false,
                camera_id: Some("cam-b".to_string()),
                points: AlignmentPointSet {
                    points: vec![
                        AlignmentPoint {
                            camera_x: 80.0,
                            camera_y: 60.0,
                            workspace_x_mm: 0.0,
                            workspace_y_mm: 0.0,
                        },
                        AlignmentPoint {
                            camera_x: 720.0,
                            camera_y: 80.0,
                            workspace_x_mm: 200.0,
                            workspace_y_mm: 0.0,
                        },
                        AlignmentPoint {
                            camera_x: 680.0,
                            camera_y: 540.0,
                            workspace_x_mm: 200.0,
                            workspace_y_mm: 200.0,
                        },
                        AlignmentPoint {
                            camera_x: 100.0,
                            camera_y: 520.0,
                            workspace_x_mm: 0.0,
                            workspace_y_mm: 200.0,
                        },
                    ],
                },
            },
        )
        .unwrap();

        assert!(alignment.image_warp.is_some());
        assert_eq!(alignment.image_width_px, Some(800));
        assert_eq!(alignment.image_height_px, Some(600));
        assert!(alignment.rmse_mm < 1e-6);
    }

    #[test]
    fn an_alignment_made_from_a_fit_passes_validation() {
        use beambench_camera::camera_fit::CameraFit;
        use beambench_common::camera::{CameraPose, FisheyeLens, LensModel, PinholeLens};
        let pinhole = LensModel::Pinhole(PinholeLens {
            focal_px: [1700.0, 1620.0],
            center_px: [1684.0, 1222.0],
            distortion: [-0.12, 0.04, 0.0008, -0.0005, -0.005],
        });
        let fisheye = LensModel::Fisheye(FisheyeLens {
            focal_px: [1500.0, 1500.0],
            center_px: [1632.0, 1224.0],
            distortion: [0.02, -0.01, 0.003, -0.001],
        });
        for (lens, height) in [(pinhole, 420.0), (fisheye, 110.0)] {
            // Looking straight down from above the middle of a 300 x 200 bed.
            let mut pose = CameraPose {
                rotation: [std::f64::consts::PI, 0.0, 0.0],
                translation_mm: [0.0; 3],
            };
            let r = pose.rotation_matrix();
            let centre = [150.0, 100.0, height];
            for row in 0..3 {
                pose.translation_mm[row] =
                    -(r[row][0] * centre[0] + r[row][1] * centre[1] + r[row][2] * centre[2]);
            }
            let fit = CameraFit {
                lens,
                pose,
                typical_error_mm: 0.1,
                worst_error_mm: 0.3,
                dropped_points: 0,
            };
            let alignment = beambench_camera::pattern_alignment::alignment_from_fit(
                &fit,
                [40.0, 30.0, 220.0, 140.0],
                81,
                (3264, 2448),
                (300.0, 200.0),
            )
            .unwrap();
            validate_camera_alignment(&alignment).unwrap();
        }
    }

    #[test]
    fn switching_cameras_and_deselecting_preserves_per_camera_alignment_and_calibration() {
        let ctx = ctx_with_active_profile();
        select_camera(&ctx, Some("cam-a".to_string())).unwrap();
        let cal_a = test_calibration();
        let align_a = test_alignment();
        save_camera_calibration(
            &ctx,
            SaveCameraCalibrationInput {
                camera_id: "cam-a".to_string(),
                calibration: cal_a.clone(),
            },
        )
        .unwrap();
        save_camera_alignment(&ctx, Some("cam-a".to_string()), align_a.clone()).unwrap();

        // Switch A -> B: B has no saved mapping, but A's mapping is archived.
        select_camera(&ctx, Some("cam-b".to_string())).unwrap();
        let state_b = get_overlay_state(&ctx).unwrap();
        assert_eq!(state_b.selected_camera_id.as_deref(), Some("cam-b"));
        assert!(state_b.calibration.is_none());
        assert!(state_b.alignment.is_none());

        // Switch B -> A: A's calibration & alignment are restored automatically.
        select_camera(&ctx, Some("cam-a".to_string())).unwrap();
        let state_a = get_overlay_state(&ctx).unwrap();
        assert_eq!(state_a.calibration, Some(cal_a.clone()));
        assert_eq!(state_a.alignment, Some(align_a.clone()));

        // Switch A -> None -> A: A's calibration & alignment survive deselection.
        select_camera(&ctx, None).unwrap();
        let state_none = get_overlay_state(&ctx).unwrap();
        assert!(state_none.selected_camera_id.is_none());
        assert!(state_none.calibration.is_none());
        assert!(state_none.alignment.is_none());

        select_camera(&ctx, Some("cam-a".to_string())).unwrap();
        let state_a_again = get_overlay_state(&ctx).unwrap();
        assert_eq!(state_a_again.calibration, Some(cal_a.clone()));
        assert_eq!(state_a_again.alignment, Some(align_a));

        // Explicit Reset clears the archived entry so switching away and back does not resurrect it.
        reset_camera_alignment(&ctx, Some("cam-a".to_string())).unwrap();
        select_camera(&ctx, Some("cam-b".to_string())).unwrap();
        select_camera(&ctx, Some("cam-a".to_string())).unwrap();
        assert!(get_camera_alignment(&ctx).unwrap().is_none());
        assert_eq!(get_camera_calibration(&ctx, None).unwrap(), Some(cal_a));

        reset_camera_calibration(&ctx, Some("cam-a".to_string())).unwrap();
        let profile = active_profile(&ctx).unwrap();
        assert!(!profile.camera_configs.contains_key("cam-a"));
    }

    #[test]
    fn reconcile_migrates_macos_and_windows_legacy_camera_ids_without_losing_alignment() {
        // 1. macOS legacy UVC port ID -> canonical uvc-<vid>-<pid>.
        let alignment = test_alignment();
        let calibration = test_calibration();
        let mut mac_profile = MachineProfile {
            name: "Mac BSL".to_string(),
            firmware_type: "bsl".to_string(),
            selected_camera_id: Some("camera-native:0x1422200c45636d".to_string()),
            camera_calibration: Some(calibration.clone()),
            camera_alignment: Some(alignment.clone()),
            ..Default::default()
        };
        mac_profile.camera_configs.insert(
            "camera-native:0x1422200c45636d".to_string(),
            beambench_core::SavedCameraConfig {
                display_name: None,
                calibration: Some(calibration.clone()),
                alignment: Some(alignment.clone()),
            },
        );
        let mut settings = AppSettings::default();
        settings.active_profile_id = Some(mac_profile.id);
        settings.machine_profiles.push(mac_profile);
        let ctx = ServiceContext::with_settings(settings);
        *ctx.camera_devices_override.lock().unwrap() = Some(vec![CameraDeviceInfo {
            camera_id: "camera-native:uvc-0c45-636d".to_string(),
            display_name: "LP-OCM-G160U2C-J".to_string(),
            backend_kind: beambench_common::CameraBackendKind::Native,
            available: true,
            width_px: 0,
            height_px: 0,
            status_text: "Ready".to_string(),
            legacy_camera_ids: vec!["camera-native:0x11422200c45636d".to_string()],
        }]);

        let devices = list_devices(&ctx).unwrap();
        assert_eq!(devices.len(), 1);
        let migrated = active_profile(&ctx).unwrap();
        assert_eq!(
            migrated.selected_camera_id.as_deref(),
            Some("camera-native:uvc-0c45-636d")
        );
        assert_eq!(
            migrated.selected_camera_name.as_deref(),
            Some("LP-OCM-G160U2C-J")
        );
        assert_eq!(migrated.camera_calibration, Some(calibration.clone()));
        assert_eq!(migrated.camera_alignment, Some(alignment.clone()));
        assert!(
            !migrated
                .camera_configs
                .contains_key("camera-native:0x1422200c45636d")
        );
        assert!(
            migrated
                .camera_configs
                .contains_key("camera-native:uvc-0c45-636d")
        );

        // 2. Windows/Linux legacy numeric ID shifted from index 0 -> index 1 on a BSL profile.
        let win_profile = MachineProfile {
            name: "Win BSL".to_string(),
            firmware_type: "bsl".to_string(),
            selected_camera_id: Some("camera-native:0".to_string()),
            camera_alignment: Some(alignment.clone()),
            ..Default::default()
        };
        let mut settings = AppSettings::default();
        settings.active_profile_id = Some(win_profile.id);
        settings.machine_profiles.push(win_profile);
        let ctx = ServiceContext::with_settings(settings);
        *ctx.camera_devices_override.lock().unwrap() = Some(vec![
            CameraDeviceInfo {
                camera_id: "camera-native:usb-046d-085e-mi00".to_string(),
                display_name: "Logitech Brio".to_string(),
                backend_kind: beambench_common::CameraBackendKind::Native,
                available: true,
                width_px: 0,
                height_px: 0,
                status_text: "Ready".to_string(),
                legacy_camera_ids: vec!["camera-native:0".to_string()],
            },
            CameraDeviceInfo {
                camera_id: "camera-native:usb-0c45-636d-mi00".to_string(),
                display_name: "LP-OCM-G160U2C-J".to_string(),
                backend_kind: beambench_common::CameraBackendKind::Native,
                available: true,
                width_px: 0,
                height_px: 0,
                status_text: "Ready".to_string(),
                legacy_camera_ids: vec!["camera-native:1".to_string()],
            },
        ]);

        let overlay = get_overlay_state(&ctx).unwrap();
        assert_eq!(
            overlay.selected_camera_id.as_deref(),
            Some("camera-native:usb-0c45-636d-mi00")
        );
        assert_eq!(overlay.alignment, Some(alignment));
        assert_eq!(
            active_profile(&ctx)
                .unwrap()
                .selected_camera_name
                .as_deref(),
            Some("LP-OCM-G160U2C-J")
        );
    }

    #[test]
    fn save_profile_preserves_camera_configs_and_selected_camera_name() {
        let ctx = ctx_with_active_profile();
        select_camera(&ctx, Some("cam-a".to_string())).unwrap();
        let align_a = test_alignment();
        save_camera_alignment(&ctx, Some("cam-a".to_string()), align_a.clone()).unwrap();
        select_camera(&ctx, Some("cam-b".to_string())).unwrap();

        let mut profile = active_profile(&ctx).unwrap();
        profile.notes = "Updated notes".to_string();
        let saved = crate::ops::machine::save_profile(&ctx, profile).unwrap();
        assert_eq!(saved.selected_camera_name.as_deref(), Some("Camera B"));
        assert_eq!(
            saved
                .camera_configs
                .get("cam-a")
                .and_then(|cfg| cfg.alignment.as_ref()),
            Some(&align_a)
        );
    }

    #[test]
    fn saving_manual_alignment_at_new_resolution_with_older_calibration_keeps_overlay_ready() {
        let ctx = ctx_with_active_profile();
        select_camera(&ctx, Some("cam-a".to_string())).unwrap();
        capture_camera_frame(&ctx, None).unwrap();
        save_camera_calibration(
            &ctx,
            SaveCameraCalibrationInput {
                camera_id: "cam-a".to_string(),
                calibration: test_calibration(), // 640x480
            },
        )
        .unwrap();
        save_camera_alignment(&ctx, Some("cam-a".to_string()), test_alignment()).unwrap();

        // Capture a 2x2 frame -> mismatched against the 640x480 alignment.
        save_camera_frame_bytes(
            &ctx,
            SaveCameraFrameBytesInput {
                camera_id: "cam-a".to_string(),
                image_data: test_png(2, 2),
                width_px: 2,
                height_px: 2,
                media_type: "image/png".to_string(),
            },
        )
        .unwrap();
        let mismatched = get_camera_state(&ctx).unwrap();
        assert!(!mismatched.overlay_ready);
        assert_eq!(
            mismatched.display.status,
            CameraOverlayStatus::PreviewFittedToBed
        );

        // Saving a new manual alignment for the 2x2 frame keeps overlay_ready = true
        // even though an older 640x480 calibration is still stored on the profile.
        let saved = save_overlay_draft_alignment(&ctx).unwrap();
        assert!(saved.overlay_ready);
        assert_eq!(saved.display.status, CameraOverlayStatus::SavedAlignment);
        assert!(saved.display.effective_transform.is_some());
        let new_alignment = saved.alignment.expect("alignment should be saved");
        assert_eq!(new_alignment.image_width_px, Some(2));
        assert_eq!(new_alignment.image_height_px, Some(2));
        assert!(saved.calibration.is_some());
    }

    #[test]
    fn saving_profile_with_different_camera_clears_cached_frame_and_overlay_draft() {
        let ctx = ctx_with_active_profile();
        let align_a = test_alignment();
        let mut align_b = test_alignment();
        align_b.image_width_px = Some(800);
        align_b.image_height_px = Some(600);
        align_b.transform.translation_x = 42.0;

        select_camera(&ctx, Some("cam-a".to_string())).unwrap();
        save_camera_alignment(&ctx, Some("cam-a".to_string()), align_a).unwrap();
        select_camera(&ctx, Some("cam-b".to_string())).unwrap();
        save_camera_alignment(&ctx, Some("cam-b".to_string()), align_b.clone()).unwrap();

        // Capture a frame on Camera A and create a dirty overlay draft.
        select_camera(&ctx, Some("cam-a".to_string())).unwrap();
        let frame_a = capture_camera_frame(&ctx, None).unwrap();
        let before = update_overlay_transform(
            &ctx,
            CameraOverlayTransformCommand {
                nudge: Some(CameraOverlayNudge { dx: 15.0, dy: 0.0 }),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            before.frame.as_ref().map(|f| f.handle_id.as_str()),
            Some(frame_a.handle_id.as_str())
        );
        assert!(before.overlay_ready);
        assert!(before.display.draft_overlay_transform.is_some());
        assert!(before.display.draft_dirty);

        // Switch from Camera A to Camera B through machine::save_profile.
        let mut current = active_profile(&ctx).unwrap();
        current.selected_camera_id = Some("cam-b".to_string());
        let saved = crate::ops::machine::save_profile(&ctx, current).unwrap();
        assert_eq!(saved.selected_camera_id.as_deref(), Some("cam-b"));
        assert_eq!(saved.camera_alignment, Some(align_b));

        // Camera A's cached frame and overlay runtime draft MUST be cleared so
        // Camera A's image is never shown with Camera B's alignment.
        let after = get_camera_state(&ctx).unwrap();
        assert_eq!(after.selected_camera_id.as_deref(), Some("cam-b"));
        assert!(after.frame.is_none());
        assert!(!after.overlay_ready);
        assert!(after.display.draft_overlay_transform.is_none());
        assert!(!after.display.draft_dirty);
    }

    #[test]
    fn unrelated_camera_cannot_steal_archived_numeric_legacy_config_or_bsl_alignment() {
        let mut profile = beambench_core::MachineProfile {
            firmware_type: "bsl".to_string(),
            selected_camera_id: Some("camera-native:0".to_string()),
            selected_camera_name: None,
            camera_alignment: Some(test_alignment()),
            ..Default::default()
        };
        profile.camera_configs.insert(
            "camera-native:0".to_string(),
            beambench_core::SavedCameraConfig {
                display_name: None,
                calibration: None,
                alignment: Some(test_alignment()),
            },
        );
        let settings = beambench_core::AppSettings {
            active_profile_id: Some(profile.id),
            machine_profiles: vec![profile],
            ..Default::default()
        };
        let ctx = ServiceContext::with_settings(settings);

        let webcam = CameraDeviceInfo {
            camera_id: "camera-native:usb-046d-085e-mi00".to_string(),
            display_name: "Logitech Brio".to_string(),
            backend_kind: beambench_common::CameraBackendKind::Native,
            available: true,
            width_px: 1920,
            height_px: 1080,
            status_text: "Ready".to_string(),
            legacy_camera_ids: vec!["camera-native:0".to_string()],
        };
        let factory = CameraDeviceInfo {
            camera_id: "camera-native:usb-0c45-636d-mi00".to_string(),
            display_name: camera_backend::BSL_FOCUS_CAMERA.to_string(),
            backend_kind: beambench_common::CameraBackendKind::Native,
            available: true,
            width_px: 3264,
            height_px: 2448,
            status_text: "Ready".to_string(),
            legacy_camera_ids: vec!["camera-native:1".to_string()],
        };

        // 1. Factory camera disconnected, Logitech sits at index 0: reconciliation must preserve
        // unresolved legacy camera-native:0 rather than assigning alignment to Logitech.
        *ctx.camera_devices_override.lock().unwrap() = Some(vec![webcam.clone()]);
        let after_webcam_only =
            reconcile_active_profile_camera_with_devices(&ctx, &[webcam.clone()])
                .unwrap()
                .unwrap();
        assert_eq!(
            after_webcam_only.selected_camera_id.as_deref(),
            Some("camera-native:0")
        );
        assert!(
            after_webcam_only
                .camera_configs
                .contains_key("camera-native:0")
        );
        assert!(
            !after_webcam_only
                .camera_configs
                .contains_key(&webcam.camera_id)
        );

        // 2. Selecting the Logitech webcam while the factory camera is disconnected must not
        // steal the archived legacy alignment; it stays archived under camera-native:0.
        select_camera(&ctx, Some(webcam.camera_id.clone())).unwrap();
        let after_select_webcam = active_profile(&ctx).unwrap();
        assert_eq!(
            after_select_webcam.selected_camera_id.as_deref(),
            Some(webcam.camera_id.as_str())
        );
        assert!(after_select_webcam.camera_alignment.is_none());
        assert!(
            after_select_webcam
                .camera_configs
                .contains_key("camera-native:0")
        );

        // Both selection paths must restore the archived settings, and neither
        // may guess between cameras with the same name.
        let mut second = factory.clone();
        second.camera_id.push_str("-2");
        second.legacy_camera_ids = vec!["camera-native:2".to_string()];
        for via_settings in [false, true] {
            for ambiguous in [false, true] {
                let profile = after_select_webcam.clone();
                let test_ctx = ServiceContext::with_settings(AppSettings {
                    active_profile_id: Some(profile.id),
                    machine_profiles: vec![profile.clone()],
                    ..Default::default()
                });
                let mut connected = vec![webcam.clone(), factory.clone()];
                if ambiguous {
                    connected.push(second.clone());
                }
                *test_ctx.camera_devices_override.lock().unwrap() = Some(connected);
                if via_settings {
                    let mut edited = profile;
                    edited.selected_camera_id = Some(factory.camera_id.clone());
                    crate::ops::machine::save_profile(&test_ctx, edited).unwrap();
                } else {
                    select_camera(&test_ctx, Some(factory.camera_id.clone())).unwrap();
                }
                let restored = get_camera_state(&test_ctx).unwrap();
                let stored = active_profile(&test_ctx).unwrap();
                assert_eq!(
                    restored.selected_camera_id.as_ref(),
                    Some(&factory.camera_id)
                );
                assert_eq!(
                    stored.camera_configs.contains_key("camera-native:0"),
                    ambiguous
                );
                assert_eq!(
                    stored.camera_configs.contains_key(&factory.camera_id),
                    !ambiguous
                );
                if ambiguous {
                    assert!(restored.alignment.is_none());
                } else {
                    assert_eq!(restored.alignment, after_webcam_only.camera_alignment);
                }
            }
        }

        // 3. Reconnecting the factory camera at a different OS index (index 1) and selecting it
        // again recovers the archived camera-native:0 alignment and migrates it to the stable ID.
        *ctx.camera_devices_override.lock().unwrap() = Some(vec![webcam.clone(), factory.clone()]);
        select_camera(&ctx, Some(factory.camera_id.clone())).unwrap();
        let after_select_factory = active_profile(&ctx).unwrap();
        assert_eq!(
            after_select_factory.selected_camera_id.as_deref(),
            Some(factory.camera_id.as_str())
        );
        assert!(after_select_factory.camera_alignment.is_some());
        assert!(
            after_select_factory
                .camera_configs
                .contains_key(&factory.camera_id)
        );
        assert!(
            !after_select_factory
                .camera_configs
                .contains_key("camera-native:0")
        );

        // 4. Direct reconciliation when factory returns without switching away also migrates cleanly.
        let unswitched_profile = after_webcam_only;
        let unswitched_ctx = ServiceContext::with_settings(beambench_core::AppSettings {
            active_profile_id: Some(unswitched_profile.id),
            machine_profiles: vec![unswitched_profile],
            ..Default::default()
        });
        let after_factory_returns = reconcile_active_profile_camera_with_devices(
            &unswitched_ctx,
            &[webcam, factory.clone()],
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            after_factory_returns.selected_camera_id.as_deref(),
            Some(factory.camera_id.as_str())
        );
        assert!(after_factory_returns.camera_alignment.is_some());
        assert!(
            after_factory_returns
                .camera_configs
                .contains_key(&factory.camera_id)
        );
    }

    #[test]
    fn network_camera_url_lifecycle_capture_alignment_and_removal() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let png = test_png(640, 480);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server_png = png.clone();
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                if let Ok((mut stream, _)) = listener.accept() {
                    let mut req = [0u8; 1024];
                    let _ = stream.read(&mut req);
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        server_png.len()
                    );
                    let _ = stream.write_all(header.as_bytes());
                    let _ = stream.write_all(&server_png);
                }
            }
        });

        let ctx = ctx_with_active_profile();
        let url = format!("http://127.0.0.1:{port}/snapshot.png");

        // 1. Test endpoint without mutating profile.
        let probe = test_network_camera_url(url.clone()).unwrap();
        assert_eq!((probe.width_px, probe.height_px), (640, 480));
        assert_eq!(probe.media_type, "image/png");
        assert!(active_profile(&ctx).unwrap().network_camera_url.is_none());

        // 2. Reject invalid scheme cleanly.
        let bad = set_network_camera_url(&ctx, Some("file:///etc/passwd".into()), true);
        assert!(bad.is_err());

        // 3. Configure and select network camera URL.
        let device = set_network_camera_url(&ctx, Some(url.clone()), true)
            .unwrap()
            .expect("device returned");
        assert_eq!(device.backend_kind, CameraBackendKind::NetworkHttp);
        assert!(
            device
                .camera_id
                .starts_with(camera_backend::NETWORK_CAMERA_PREFIX)
        );

        let devices = list_devices(&ctx).unwrap();
        assert!(devices.iter().any(|d| d.camera_id == device.camera_id));
        assert_eq!(
            active_profile(&ctx).unwrap().selected_camera_id.as_deref(),
            Some(device.camera_id.as_str())
        );

        // 4. Capture a frame via the normal capture pipeline and save alignment.
        let frame = capture_camera_frame(&ctx, None).unwrap();
        assert_eq!((frame.width_px, frame.height_px), (640, 480));
        assert_eq!(frame.media_type, "image/png");
        let saved_alignment = save_camera_alignment(&ctx, None, test_alignment()).unwrap();
        assert_eq!(saved_alignment.image_width_px, Some(640));

        // 5. Switch to another camera and back; alignment is preserved.
        select_camera(&ctx, Some("cam-a".into())).unwrap();
        assert!(active_profile(&ctx).unwrap().camera_alignment.is_none());
        select_camera(&ctx, Some(device.camera_id.clone())).unwrap();
        assert!(active_profile(&ctx).unwrap().camera_alignment.is_some());

        // 6. Removing network camera URL clears it, archives alignment, and deselects.
        let removed = set_network_camera_url(&ctx, None, true).unwrap();
        assert!(removed.is_none());
        let profile = active_profile(&ctx).unwrap();
        assert!(profile.network_camera_url.is_none());
        assert!(profile.selected_camera_id.is_none());
        assert!(profile.camera_configs.contains_key(&device.camera_id));
        assert!(
            !list_devices(&ctx)
                .unwrap()
                .iter()
                .any(|d| d.camera_id == device.camera_id)
        );

        let _ = std::fs::remove_file(&frame.file_path);
        server.join().unwrap();
    }

    #[test]
    fn switching_between_distinct_network_cameras_isolates_alignment_and_calibration() {
        let ctx = ctx_with_active_profile();

        let url_a = "http://192.168.1.50:8080/stream.mjpg?cam=1&token=tok_a".to_string();
        let url_b = "http://192.168.1.50:8080/stream.mjpg?cam=2&token=tok_a".to_string();

        let dev_a = set_network_camera_url(&ctx, Some(url_a.clone()), true)
            .unwrap()
            .expect("device A");
        let saved_cal = CameraCalibration {
            transform: SimilarityTransform {
                scale: 0.5,
                rotation_deg: 1.5,
                translation_x: 12.0,
                translation_y: 18.0,
            },
            image_width_px: 640,
            image_height_px: 480,
            rmse_px: 0.4,
            quality_score: 0.96,
            solved_at: Utc::now().to_rfc3339(),
        };
        save_camera_calibration(
            &ctx,
            SaveCameraCalibrationInput {
                camera_id: dev_a.camera_id.clone(),
                calibration: saved_cal.clone(),
            },
        )
        .unwrap();
        let align_a =
            save_camera_alignment(&ctx, Some(dev_a.camera_id.clone()), test_alignment()).unwrap();
        assert!(active_profile(&ctx).unwrap().camera_alignment.is_some());
        assert!(active_profile(&ctx).unwrap().camera_calibration.is_some());

        // Switching to a different network camera on the same host must NOT inherit A's alignment or calibration.
        let dev_b = set_network_camera_url(&ctx, Some(url_b.clone()), true)
            .unwrap()
            .expect("device B");
        assert_ne!(dev_a.camera_id, dev_b.camera_id);

        let profile_on_b = active_profile(&ctx).unwrap();
        assert_eq!(
            profile_on_b.selected_camera_id.as_deref(),
            Some(dev_b.camera_id.as_str())
        );
        assert!(
            profile_on_b.camera_alignment.is_none(),
            "camera B must not inherit camera A's alignment"
        );
        assert!(
            profile_on_b.camera_calibration.is_none(),
            "camera B must not inherit camera A's calibration"
        );
        assert!(profile_on_b.camera_configs.contains_key(&dev_a.camera_id));

        // Switching back to camera A (even with a rotated auth token) restores camera A's alignment and calibration.
        let url_a_rotated =
            "http://192.168.1.50:8080/stream.mjpg?cam=1&token=tok_rotated".to_string();
        let dev_a_again = set_network_camera_url(&ctx, Some(url_a_rotated), true)
            .unwrap()
            .expect("device A restored");
        assert_eq!(dev_a_again.camera_id, dev_a.camera_id);
        let profile_back_on_a = active_profile(&ctx).unwrap();
        assert_eq!(profile_back_on_a.camera_alignment, Some(align_a));
        assert_eq!(profile_back_on_a.camera_calibration, Some(saved_cal));

        // Storing an xTool V2 camera snapshot for a different camera ID must not reuse camera A's alignment.
        let mut jpeg_buf = Vec::new();
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            32,
            24,
            image::Rgb([80, 120, 160]),
        ))
        .write_to(
            &mut std::io::Cursor::new(&mut jpeg_buf),
            image::ImageFormat::Jpeg,
        )
        .unwrap();
        let xtool_frame = store_xtool_v2_camera_jpeg(&ctx, "xtool_v2:p3", jpeg_buf).unwrap();
        let _ = std::fs::remove_file(&xtool_frame.file_path);
        let profile_on_xtool = active_profile(&ctx).unwrap();
        assert_eq!(
            profile_on_xtool.selected_camera_id.as_deref(),
            Some("xtool_v2:p3")
        );
        assert!(
            profile_on_xtool.camera_alignment.is_none(),
            "xtool_v2:p3 must not inherit camera A's alignment"
        );
        assert!(
            profile_on_xtool
                .camera_configs
                .contains_key(&dev_a.camera_id)
        );

        // Storing an Aliencell Wi-Fi bed camera snapshot stores under aliencell:bed and exposes it in overlay state.
        let mut aliencell_jpg = Vec::new();
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            64,
            48,
            image::Rgb([40, 140, 90]),
        ))
        .write_to(
            &mut std::io::Cursor::new(&mut aliencell_jpg),
            image::ImageFormat::Jpeg,
        )
        .unwrap();
        let aliencell_frame =
            store_aliencell_camera_jpeg(&ctx, "aliencell:bed", aliencell_jpg).unwrap();
        let overlay = get_overlay_state(&ctx).unwrap();
        assert_eq!(overlay.selected_camera_id.as_deref(), Some("aliencell:bed"));
        assert_eq!(
            overlay.frame.as_ref().map(|f| f.handle_id.as_str()),
            Some(aliencell_frame.handle_id.as_str())
        );
        let profile_on_aliencell = active_profile(&ctx).unwrap();
        assert_eq!(
            profile_on_aliencell.selected_camera_name.as_deref(),
            Some("Aliencell Camera")
        );
        assert!(profile_on_aliencell.camera_alignment.is_none());
        let _ = std::fs::remove_file(&aliencell_frame.file_path);
    }
}
