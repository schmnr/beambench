use std::sync::Arc;

use beambench_common::{
    AlignmentPointSet, CalibrationPointSet, CalibrationSolveResult, CameraAgentState,
    CameraAlignment, CameraCalibration, CameraDeviceInfo, CameraFrameHandle, CameraOverlayState,
    NetworkCameraProbeResult, SimilarityTransform,
};
use beambench_service::ServiceContext;
use beambench_service::ops::camera;

/// Capture a still frame from the selected or specified camera, store it for overlay use and return its handle.
pub async fn capture_camera_frame(
    camera_id: Option<String>,
    svc: Arc<ServiceContext>,
) -> Result<CameraFrameHandle, String> {
    tokio::task::spawn_blocking(move || {
        camera::capture_camera_frame(&svc, camera_id).map_err(String::from)
    })
    .await
    .map_err(|error| format!("Camera capture task failed: {error}"))?
}

/// Update the unsaved draft camera overlay position, scale and rotation and return the updated camera state.
pub fn commit_camera_overlay_transform(
    transform: SimilarityTransform,
    svc: Arc<ServiceContext>,
) -> Result<CameraAgentState, String> {
    camera::update_overlay_transform(
        &svc,
        camera::CameraOverlayTransformCommand {
            set: Some(camera::CameraOverlayTransformPatch {
                x: Some(transform.translation_x),
                y: Some(transform.translation_y),
                scale: Some(transform.scale),
                rotation_deg: Some(transform.rotation_deg),
            }),
            nudge: None,
            scale_factor: None,
            rotate_deg: None,
        },
    )
    .map_err(Into::into)
}

/// Return the saved camera alignment for the active machine profile, or null if none is set.
pub fn get_camera_alignment(svc: Arc<ServiceContext>) -> Result<Option<CameraAlignment>, String> {
    camera::get_camera_alignment(&svc).map_err(Into::into)
}

/// Return the saved lens calibration for the active profile camera, or null if unset or mismatched.
pub fn get_camera_calibration(
    camera_id: Option<String>,
    svc: Arc<ServiceContext>,
) -> Result<Option<CameraCalibration>, String> {
    camera::get_camera_calibration(&svc, camera_id).map_err(Into::into)
}

/// Return selected camera, latest frame handle, saved calibration and alignment, and overlay readiness.
pub fn get_camera_overlay_state(svc: Arc<ServiceContext>) -> Result<CameraOverlayState, String> {
    camera::get_overlay_state(&svc).map_err(Into::into)
}

/// Lists camera devices, so it runs off the main thread.
pub async fn place_camera_pattern(
    width_mm: f64,
    height_mm: f64,
    camera_id: Option<String>,
    svc: Arc<ServiceContext>,
) -> Result<camera::pattern_lineup::CameraPatternPlaced, String> {
    tokio::task::spawn_blocking(move || {
        camera::pattern_lineup::place_camera_pattern(&svc, camera_id, width_mm, height_mm)
            .map_err(String::from)
    })
    .await
    .map_err(|error| format!("Placing the camera pattern failed: {error}"))?
}

/// Clear the saved camera alignment for the active profile camera and reset draft overlay state.
pub fn reset_camera_alignment(
    camera_id: Option<String>,
    svc: Arc<ServiceContext>,
) -> Result<(), String> {
    camera::reset_camera_alignment(&svc, camera_id).map_err(Into::into)
}

/// Clear the saved lens calibration for the active profile camera and reset draft overlay state.
pub fn reset_camera_calibration(
    camera_id: Option<String>,
    svc: Arc<ServiceContext>,
) -> Result<(), String> {
    camera::reset_camera_calibration(&svc, camera_id).map_err(Into::into)
}

/// Validate and save lens calibration for a camera on the active profile, requiring matching frame dimensions.
pub fn save_camera_calibration(
    camera_id: String,
    calibration: CameraCalibration,
    svc: Arc<ServiceContext>,
) -> Result<CameraCalibration, String> {
    camera::save_camera_calibration(
        &svc,
        camera::SaveCameraCalibrationInput {
            camera_id,
            calibration,
        },
    )
    .map_err(Into::into)
}

/// Select a camera on the active profile or deselect when omitted, restoring saved config and returning its ID.
pub fn select_camera_device(
    camera_id: Option<String>,
    svc: Arc<ServiceContext>,
) -> Result<Option<String>, String> {
    camera::select_camera(&svc, camera_id).map_err(Into::into)
}

/// Adjust a saved pattern camera alignment for material thickness in mm above the bed and return the alignment.
pub fn set_camera_material_thickness(
    thickness_mm: f64,
    svc: Arc<ServiceContext>,
) -> Result<CameraAlignment, String> {
    camera::set_camera_material_thickness(&svc, thickness_mm).map_err(Into::into)
}

/// Save or clear the active profile network camera URL, selecting it by default and returning device info or null.
pub fn set_network_camera_url(
    url: Option<String>,
    select: Option<bool>,
    svc: Arc<ServiceContext>,
) -> Result<Option<CameraDeviceInfo>, String> {
    camera::set_network_camera_url(&svc, url, select.unwrap_or(true)).map_err(Into::into)
}

/// Compute a camera-to-bed alignment from point correspondences without saving it and return the result.
pub fn solve_camera_alignment(
    physical_bed: Option<bool>,
    camera_id: Option<String>,
    points: AlignmentPointSet,
    svc: Arc<ServiceContext>,
) -> Result<CameraAlignment, String> {
    camera::solve_camera_alignment(
        &svc,
        camera::CameraAlignmentInput {
            physical_bed: physical_bed.unwrap_or(false),
            camera_id,
            points,
        },
    )
    .map_err(Into::into)
}

/// Solve lens calibration from calibration points without saving it, selecting the camera and returning the fit.
pub fn solve_camera_calibration(
    camera_id: String,
    points: CalibrationPointSet,
    svc: Arc<ServiceContext>,
) -> Result<CalibrationSolveResult, String> {
    camera::solve_camera_calibration(&svc, camera::CameraCalibrationInput { camera_id, points })
        .map_err(Into::into)
}

/// Decodes full-size pictures and fits the camera, which takes seconds, so
/// it runs off the main thread and the window stays responsive.
pub async fn solve_pattern_alignment(
    after_frame_id: String,
    before_frame_id: Option<String>,
    camera_id: Option<String>,
    marks: Option<[(f64, f64); 3]>,
    svc: Arc<ServiceContext>,
) -> Result<camera::pattern_lineup::PatternSolution, String> {
    tokio::task::spawn_blocking(move || {
        camera::pattern_lineup::solve_pattern_alignment(
            &svc,
            camera_id,
            after_frame_id,
            before_frame_id,
            marks,
        )
        .map_err(String::from)
    })
    .await
    .map_err(|error| format!("Lining up the camera failed: {error}"))?
}

/// Fetch one test frame from a network camera URL and return pixel dimensions and media type without saving.
pub async fn test_network_camera_url(url: String) -> Result<NetworkCameraProbeResult, String> {
    tokio::task::spawn_blocking(move || camera::test_network_camera_url(url).map_err(String::from))
        .await
        .map_err(|error| format!("Network camera test task failed: {error}"))?
}

/// Validate and persist a camera alignment on the active profile, requiring matching frame dimensions if captured.
pub fn update_camera_alignment(
    alignment: CameraAlignment,
    camera_id: Option<String>,
    svc: Arc<ServiceContext>,
) -> Result<CameraAlignment, String> {
    camera::save_camera_alignment(&svc, camera_id, alignment).map_err(Into::into)
}

/// Load an image from the host as a camera frame for calibration or alignment.
/// The same image size, media type and camera checks apply as in the desktop.
pub fn load_camera_frame(
    svc: Arc<ServiceContext>,
    camera_id: String,
    path: String,
) -> beambench_service::ServiceResult<CameraFrameHandle> {
    use beambench_service::ServiceError;
    use std::io::Read;
    let mut image_data = Vec::new();
    std::fs::File::open(path)?
        .take(camera::MAX_CAMERA_FRAME_BYTES as u64 + 1)
        .read_to_end(&mut image_data)?;
    if image_data.len() > camera::MAX_CAMERA_FRAME_BYTES {
        return Err(ServiceError::invalid_input("Camera frame is too large"));
    }
    let reader =
        image::ImageReader::new(std::io::Cursor::new(&image_data)).with_guessed_format()?;
    let media_type = reader
        .format()
        .ok_or_else(|| ServiceError::invalid_input("Unknown image format"))?
        .to_mime_type()
        .to_owned();
    let (width_px, height_px) = reader
        .into_dimensions()
        .map_err(|e| ServiceError::invalid_input(e.to_string()))?;
    camera::save_camera_frame_bytes(
        &svc,
        camera::SaveCameraFrameBytesInput {
            camera_id,
            image_data,
            width_px,
            height_px,
            media_type,
        },
    )
}
