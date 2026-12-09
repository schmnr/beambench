use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CameraBackendKind {
    MockSnapshot,
    Native,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CameraDeviceInfo {
    pub camera_id: String,
    pub display_name: String,
    pub backend_kind: CameraBackendKind,
    pub available: bool,
    pub width_px: u32,
    pub height_px: u32,
    pub status_text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SimilarityTransform {
    pub scale: f64,
    pub rotation_deg: f64,
    pub translation_x: f64,
    pub translation_y: f64,
}

impl Default for SimilarityTransform {
    fn default() -> Self {
        Self {
            scale: 1.0,
            rotation_deg: 0.0,
            translation_x: 0.0,
            translation_y: 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CalibrationPoint {
    pub image_x: f64,
    pub image_y: f64,
    pub reference_x: f64,
    pub reference_y: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CalibrationPointSet {
    pub image_width_px: u32,
    pub image_height_px: u32,
    pub points: Vec<CalibrationPoint>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CameraCalibration {
    pub image_width_px: u32,
    pub image_height_px: u32,
    pub transform: SimilarityTransform,
    pub rmse_px: f64,
    pub quality_score: f64,
    pub solved_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CalibrationSolveResult {
    pub calibration: CameraCalibration,
    pub point_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AlignmentPoint {
    pub camera_x: f64,
    pub camera_y: f64,
    pub workspace_x_mm: f64,
    pub workspace_y_mm: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AlignmentPointSet {
    pub points: Vec<AlignmentPoint>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CameraAlignmentSource {
    #[default]
    SolvedPoints,
    ManualAdjust,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CameraAlignment {
    /// Physical field for a camera fit whose center follows the drawing center.
    /// Untagged alignments retain their original workspace coordinates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub centered_bed_mm: Option<[f64; 2]>,
    pub transform: SimilarityTransform,
    /// Optional correction applied to the captured frame before `transform`.
    ///
    /// Older profiles omit this field and continue to use the original
    /// scale/rotation/translation-only alignment path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_warp: Option<CameraImageWarp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_width_px: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_height_px: Option<u32>,
    pub rmse_mm: f64,
    pub quality_score: f64,
    pub solved_at: String,
    #[serde(default)]
    pub source: CameraAlignmentSource,
}

/// Rectifies a captured camera frame into a flat, workspace-shaped image.
///
/// Source and destination coordinates are normalized to `[-1, 1]`. The
/// division-model coefficient corrects radial lens distortion first, then the
/// homography corrects perspective. `CameraAlignment::transform` positions the
/// resulting rectified image in workspace coordinates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CameraImageWarp {
    pub output_width_px: u32,
    pub output_height_px: u32,
    pub homography: [f64; 9],
    #[serde(default)]
    pub radial_coefficient: f64,
    /// Factory intrinsics for the raw frame recorded in the parent alignment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinhole_lens: Option<PinholeLens>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PinholeLens {
    pub focal_px: [f64; 2],
    pub center_px: [f64; 2],
    /// OpenCV pinhole distortion in k1, k2, p1, p2, k3 order.
    pub distortion: [f64; 5],
}

impl PinholeLens {
    /// Invert radial and tangential distortion. Stop at subpixel convergence,
    /// rejecting inputs where the factory model has no stable inverse.
    pub fn undistort_pixel(&self, pixel: (f64, f64)) -> Option<(f64, f64)> {
        let [fx, fy] = self.focal_px;
        let [cx, cy] = self.center_px;
        if !(fx.is_finite() && fx > 0.0 && fy.is_finite() && fy > 0.0) {
            return None;
        }
        let [k1, k2, p1, p2, k3] = self.distortion;
        let (dx, dy) = ((pixel.0 - cx) / fx, (pixel.1 - cy) / fy);
        let (mut x, mut y) = (dx, dy);
        for _ in 0..64 {
            let r2 = x * x + y * y;
            let radial = 1.0 + r2 * (k1 + r2 * (k2 + r2 * k3));
            if !radial.is_finite() || radial <= 0.0 {
                return None;
            }
            let tx = 2.0 * p1 * x * y + p2 * (r2 + 2.0 * x * x);
            let ty = p1 * (r2 + 2.0 * y * y) + 2.0 * p2 * x * y;
            if ((x * radial + tx - dx) * fx).abs() <= 1e-5
                && ((y * radial + ty - dy) * fy).abs() <= 1e-5
            {
                return Some((x * fx + cx, y * fy + cy));
            }
            x = (dx - tx) / radial;
            y = (dy - ty) / radial;
        }
        None
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CameraFrameHandle {
    pub handle_id: String,
    pub file_path: String,
    pub width_px: u32,
    pub height_px: u32,
    pub media_type: String,
    pub captured_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CameraOverlayState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub centered_bed_mm: Option<[f64; 2]>,
    pub selected_camera_id: Option<String>,
    pub frame: Option<CameraFrameHandle>,
    pub calibration: Option<CameraCalibration>,
    pub alignment: Option<CameraAlignment>,
    pub overlay_ready: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CameraOverlayStatus {
    NoFrame,
    UnsavedChanges,
    AdjustingOverlay,
    PreviewFittedToBed,
    SavedAlignment,
    NoAlignment,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CameraOverlayRuntimeState {
    pub overlay_visible: bool,
    pub overlay_opacity: f64,
    pub draft_overlay_transform: Option<SimilarityTransform>,
    pub draft_base_transform: Option<SimilarityTransform>,
    pub draft_dirty: bool,
    pub overlay_adjust_mode: bool,
}

impl Default for CameraOverlayRuntimeState {
    fn default() -> Self {
        Self {
            overlay_visible: false,
            overlay_opacity: 0.4,
            draft_overlay_transform: None,
            draft_base_transform: None,
            draft_dirty: false,
            overlay_adjust_mode: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CameraOverlayDisplayState {
    pub overlay_visible: bool,
    pub overlay_opacity: f64,
    pub draft_overlay_transform: Option<SimilarityTransform>,
    pub draft_base_transform: Option<SimilarityTransform>,
    pub draft_dirty: bool,
    pub overlay_adjust_mode: bool,
    pub effective_transform: Option<SimilarityTransform>,
    pub status: CameraOverlayStatus,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CameraArtifactInfo {
    pub path: String,
    pub temporary: bool,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CameraAgentState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub centered_bed_mm: Option<[f64; 2]>,
    pub schema_version: u32,
    pub selected_camera_id: Option<String>,
    pub frame: Option<CameraFrameHandle>,
    pub calibration: Option<CameraCalibration>,
    pub alignment: Option<CameraAlignment>,
    pub overlay_ready: bool,
    pub frontend_bridge_connected: bool,
    pub display: CameraOverlayDisplayState,
    pub latest_capture: Option<CameraArtifactInfo>,
    pub latest_render: Option<CameraArtifactInfo>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CameraOverlayRenderView {
    #[default]
    Fit,
    Current,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CameraOverlayRenderOptions {
    pub output_path: String,
    pub view: CameraOverlayRenderView,
    pub format: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CameraOverlayRenderResult {
    pub schema_version: u32,
    pub path: String,
    pub view: CameraOverlayRenderView,
    pub format: String,
    pub temporary: bool,
    pub bytes: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calibration_roundtrip() {
        let calibration = CameraCalibration {
            image_width_px: 1920,
            image_height_px: 1080,
            transform: SimilarityTransform::default(),
            rmse_px: 1.25,
            quality_score: 0.9,
            solved_at: "2026-03-19T12:00:00Z".to_string(),
        };
        let json = serde_json::to_string(&calibration).unwrap();
        let restored: CameraCalibration = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.image_width_px, 1920);
        assert_eq!(restored.quality_score, 0.9);
    }

    #[test]
    fn legacy_alignment_defaults_to_solved_points_source() {
        let json = r#"{
            "transform": {
                "scale": 1.0,
                "rotation_deg": 0.0,
                "translation_x": 0.0,
                "translation_y": 0.0
            },
            "rmse_mm": 0.0,
            "quality_score": 1.0,
            "solved_at": "2026-03-19T12:00:00Z"
        }"#;
        let restored: CameraAlignment = serde_json::from_str(json).unwrap();
        assert_eq!(restored.source, CameraAlignmentSource::SolvedPoints);
        assert_eq!(restored.image_width_px, None);
        assert_eq!(restored.image_height_px, None);
        assert_eq!(restored.image_warp, None);
    }

    #[test]
    fn manual_alignment_source_roundtrips() {
        let alignment = CameraAlignment {
            transform: SimilarityTransform::default(),
            image_warp: Some(CameraImageWarp {
                output_width_px: 1600,
                output_height_px: 1200,
                homography: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
                radial_coefficient: -0.12,
                pinhole_lens: None,
            }),
            image_width_px: Some(1920),
            image_height_px: Some(1080),
            rmse_mm: 0.0,
            quality_score: 1.0,
            solved_at: "2026-03-19T12:00:00Z".to_string(),
            centered_bed_mm: None,
            source: CameraAlignmentSource::ManualAdjust,
        };
        let json = serde_json::to_string(&alignment).unwrap();
        let restored: CameraAlignment = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.source, CameraAlignmentSource::ManualAdjust);
        assert_eq!(restored.image_width_px, Some(1920));
        assert_eq!(restored.image_height_px, Some(1080));
        assert_eq!(
            restored
                .image_warp
                .as_ref()
                .map(|warp| warp.output_width_px),
            Some(1600)
        );
    }
}
