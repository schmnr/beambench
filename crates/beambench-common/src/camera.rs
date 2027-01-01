use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CameraBackendKind {
    MockSnapshot,
    Native,
    NetworkHttp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkCameraProbeResult {
    pub width_px: u32,
    pub height_px: u32,
    pub media_type: String,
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub legacy_camera_ids: Vec<String>,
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
    /// Fitted from a pattern the laser burned and the camera saw.
    Pattern,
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
    /// Full camera model fitted from a burned pattern, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern_fit: Option<PatternFit>,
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
    /// Fisheye intrinsics for the raw frame. Never set together with `pinhole_lens`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fisheye_lens: Option<FisheyeLens>,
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

impl PinholeLens {
    /// Forward OpenCV model: normalized camera coordinates (x/z, y/z) to a raw pixel.
    pub fn distort_point(&self, normalized: (f64, f64)) -> (f64, f64) {
        let [fx, fy] = self.focal_px;
        let [cx, cy] = self.center_px;
        let [k1, k2, p1, p2, k3] = self.distortion;
        let (x, y) = normalized;
        let r2 = x * x + y * y;
        let radial = 1.0 + r2 * (k1 + r2 * (k2 + r2 * k3));
        let tx = 2.0 * p1 * x * y + p2 * (r2 + 2.0 * x * x);
        let ty = p1 * (r2 + 2.0 * y * y) + 2.0 * p2 * x * y;
        ((x * radial + tx) * fx + cx, (y * radial + ty) * fy + cy)
    }
}

/// Equidistant fisheye lens: `theta_d = theta * (1 + k1 theta^2 + k2 theta^4 +
/// k3 theta^6 + k4 theta^8)`, where `theta` is the angle off the optical axis.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FisheyeLens {
    pub focal_px: [f64; 2],
    pub center_px: [f64; 2],
    pub distortion: [f64; 4],
}

impl FisheyeLens {
    fn theta_distorted(&self, theta: f64) -> f64 {
        let [k1, k2, k3, k4] = self.distortion;
        let t2 = theta * theta;
        theta * (1.0 + t2 * (k1 + t2 * (k2 + t2 * (k3 + t2 * k4))))
    }

    /// Normalized camera coordinates (x/z, y/z) to a raw pixel.
    pub fn distort_point(&self, normalized: (f64, f64)) -> (f64, f64) {
        let [fx, fy] = self.focal_px;
        let [cx, cy] = self.center_px;
        let (x, y) = normalized;
        let r = x.hypot(y);
        if r < 1e-12 {
            return (cx, cy);
        }
        let scale = self.theta_distorted(r.atan()) / r;
        (x * scale * fx + cx, y * scale * fy + cy)
    }

    /// Invert the distortion and return the pinhole-equivalent pixel (same
    /// focal and centre). Returns `None` past 89 degrees or when the inverse
    /// does not converge.
    pub fn undistort_pixel(&self, pixel: (f64, f64)) -> Option<(f64, f64)> {
        let [fx, fy] = self.focal_px;
        let [cx, cy] = self.center_px;
        if !(fx.is_finite() && fx > 0.0 && fy.is_finite() && fy > 0.0) {
            return None;
        }
        let [k1, k2, k3, k4] = self.distortion;
        let (dx, dy) = ((pixel.0 - cx) / fx, (pixel.1 - cy) / fy);
        let rd = dx.hypot(dy);
        if !rd.is_finite() {
            return None;
        }
        if rd < 1e-12 {
            return Some((cx, cy));
        }
        let max_theta = 89.0_f64.to_radians();
        let mut theta = rd;
        for _ in 0..64 {
            let t2 = theta * theta;
            let residual = self.theta_distorted(theta) - rd;
            let slope = 1.0 + t2 * (3.0 * k1 + t2 * (5.0 * k2 + t2 * (7.0 * k3 + t2 * 9.0 * k4)));
            if !residual.is_finite() || !slope.is_finite() || slope <= 0.0 {
                return None;
            }
            if (residual * fx.max(fy)).abs() <= 1e-5 {
                if !(0.0..=max_theta).contains(&theta) {
                    return None;
                }
                let r = theta.tan();
                return Some((cx + fx * r * dx / rd, cy + fy * r * dy / rd));
            }
            theta -= residual / slope;
            if !(0.0..=max_theta * 1.5).contains(&theta) {
                return None;
            }
        }
        None
    }
}

/// Either supported lens model.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LensModel {
    Pinhole(PinholeLens),
    Fisheye(FisheyeLens),
}

impl LensModel {
    pub fn undistort_pixel(&self, pixel: (f64, f64)) -> Option<(f64, f64)> {
        match self {
            Self::Pinhole(lens) => lens.undistort_pixel(pixel),
            Self::Fisheye(lens) => lens.undistort_pixel(pixel),
        }
    }

    pub fn distort_point(&self, normalized: (f64, f64)) -> (f64, f64) {
        match self {
            Self::Pinhole(lens) => lens.distort_point(normalized),
            Self::Fisheye(lens) => lens.distort_point(normalized),
        }
    }

    fn focal_and_center(&self) -> ([f64; 2], [f64; 2]) {
        match self {
            Self::Pinhole(lens) => (lens.focal_px, lens.center_px),
            Self::Fisheye(lens) => (lens.focal_px, lens.center_px),
        }
    }
}

/// Camera position relative to the bed. Camera coordinates are
/// `R * bed_point + t`, with bed points at z = 0 in millimetres.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CameraPose {
    /// Axis-angle rotation vector in radians.
    pub rotation: [f64; 3],
    pub translation_mm: [f64; 3],
}

impl CameraPose {
    /// Row-major 3x3 rotation matrix (Rodrigues).
    pub fn rotation_matrix(&self) -> [[f64; 3]; 3] {
        let [rx, ry, rz] = self.rotation;
        let angle = (rx * rx + ry * ry + rz * rz).sqrt();
        if angle < 1e-12 {
            return [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        }
        let (x, y, z) = (rx / angle, ry / angle, rz / angle);
        let (s, c) = angle.sin_cos();
        let v = 1.0 - c;
        [
            [c + x * x * v, x * y * v - z * s, x * z * v + y * s],
            [y * x * v + z * s, c + y * y * v, y * z * v - x * s],
            [z * x * v - y * s, z * y * v + x * s, c + z * z * v],
        ]
    }

    /// Signed distance of the camera centre from the bed plane, along the
    /// bed's own z axis.
    fn centre_z_mm(&self) -> f64 {
        let r = self.rotation_matrix();
        let t = self.translation_mm;
        -(r[0][2] * t[0] + r[1][2] * t[1] + r[2][2] * t[2])
    }

    /// How far the camera sits from the bed plane, in millimetres.
    pub fn height_above_bed_mm(&self) -> f64 {
        self.centre_z_mm().abs()
    }

    /// The pose as seen from a surface `height_mm` above the bed, toward the
    /// camera: a bed point on the returned pose projects where the point that
    /// far above it does on this one. `None` for a height that is negative,
    /// not a number, or within a fifth of the camera's own height of it.
    pub fn raised(&self, height_mm: f64) -> Option<CameraPose> {
        self.at_material_height(0.0, height_mm)
    }

    /// This pose was measured on the calibration board. Both thicknesses
    /// count from the bare bed, so a thinner job moves away from the camera.
    pub fn at_material_height(&self, board_mm: f64, height_mm: f64) -> Option<CameraPose> {
        let centre_z = self.centre_z_mm();
        if !board_mm.is_finite()
            || board_mm < 0.0
            || !height_mm.is_finite()
            || !centre_z.is_finite()
            || height_mm < 0.0
            || centre_z == 0.0
            || height_mm >= MAX_SURFACE_HEIGHT_FRACTION * (centre_z.abs() + board_mm)
        {
            return None;
        }
        let r = self.rotation_matrix();
        let step = (height_mm - board_mm) * centre_z.signum();
        let mut raised = *self;
        for (row, value) in raised.translation_mm.iter_mut().enumerate() {
            *value += r[row][2] * step;
        }
        Some(raised)
    }
}

/// A surface may rise this far toward the camera, as a fraction of the
/// camera's height above the bed, before its picture is too stretched to use.
const MAX_SURFACE_HEIGHT_FRACTION: f64 = 0.8;

/// Project a bed point (z = 0, millimetres) to a raw camera pixel. `None`
/// when the point is at or behind the camera plane.
pub fn project_bed_point(
    lens: &LensModel,
    pose: &CameraPose,
    bed_mm: (f64, f64),
) -> Option<(f64, f64)> {
    let r = pose.rotation_matrix();
    let t = pose.translation_mm;
    let p = [bed_mm.0, bed_mm.1];
    let cam = |row: usize| r[row][0] * p[0] + r[row][1] * p[1] + t[row];
    let z = cam(2);
    if !z.is_finite() || z <= 1e-9 {
        return None;
    }
    let pixel = lens.distort_point((cam(0) / z, cam(1) / z));
    (pixel.0.is_finite() && pixel.1.is_finite()).then_some(pixel)
}

/// Inverse of [`project_bed_point`]: the bed point (millimetres) a raw pixel
/// sees. `None` when the ray misses the bed plane in front of the camera.
pub fn bed_point_from_pixel(
    lens: &LensModel,
    pose: &CameraPose,
    pixel: (f64, f64),
) -> Option<(f64, f64)> {
    let (u, v) = lens.undistort_pixel(pixel)?;
    let ([fx, fy], [cx, cy]) = lens.focal_and_center();
    let d = [(u - cx) / fx, (v - cy) / fy, 1.0];
    let r = pose.rotation_matrix();
    let t = pose.translation_mm;
    // World ray: R^T (lambda d - t) with z = 0.
    let rt_d = |i: usize| r[0][i] * d[0] + r[1][i] * d[1] + r[2][i] * d[2];
    let rt_t = |i: usize| r[0][i] * t[0] + r[1][i] * t[1] + r[2][i] * t[2];
    let qz = rt_d(2);
    if qz.abs() < 1e-12 {
        return None;
    }
    let lambda = rt_t(2) / qz;
    if !lambda.is_finite() || lambda <= 0.0 {
        return None;
    }
    let point = (lambda * rt_d(0) - rt_t(0), lambda * rt_d(1) - rt_t(1));
    (point.0.is_finite() && point.1.is_finite()).then_some(point)
}

/// Result of fitting a lens and pose to a burned pattern.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PatternFit {
    /// The line-up kept the calibrated lens and fitted only the camera pose.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub factory_lens: bool,
    pub lens: LensModel,
    pub pose: CameraPose,
    /// Measured area in millimetres: x, y, width, height. In work-area
    /// millimetres, or on centred-field (BSL) profiles in field millimetres,
    /// the field being centred on the work area (see `centered_bed_mm`).
    pub measured_area_mm: [f64; 4],
    pub typical_error_mm: f64,
    pub worst_error_mm: f64,
    pub point_count: u32,
    /// Thickness of the board whose top defines the measured pose.
    #[serde(default, skip_serializing_if = "is_zero_mm")]
    pub calibration_thickness_mm: f64,
    /// The camera follows focus, or the bed moves to keep the surface at
    /// the same distance. Older profiles used the centred-field flag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub constant_working_distance: Option<bool>,
    /// Current material thickness from bare-bed zero. The pose stays as measured.
    #[serde(default, skip_serializing_if = "is_zero_mm")]
    pub surface_height_mm: f64,
}

fn is_zero_mm(value: &f64) -> bool {
    *value == 0.0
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
    pub frame_id: Option<String>,
    pub output_path: String,
    pub view: CameraOverlayRenderView,
    pub format: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CameraOverlayRenderResult {
    pub frame_id: Option<String>,
    pub captured_at: Option<String>,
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
                fisheye_lens: None,
            }),
            image_width_px: Some(1920),
            image_height_px: Some(1080),
            rmse_mm: 0.0,
            quality_score: 1.0,
            solved_at: "2026-03-19T12:00:00Z".to_string(),
            centered_bed_mm: None,
            source: CameraAlignmentSource::ManualAdjust,
            pattern_fit: None,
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

    fn sample_pinhole() -> PinholeLens {
        PinholeLens {
            focal_px: [1700.0, 1620.0],
            center_px: [1684.0, 1222.0],
            distortion: [-0.12, 0.04, 0.0008, -0.0005, -0.005],
        }
    }

    fn sample_fisheye() -> FisheyeLens {
        FisheyeLens {
            focal_px: [900.0, 900.0],
            center_px: [1632.0, 1224.0],
            distortion: [0.02, -0.01, 0.003, -0.001],
        }
    }

    #[test]
    fn pinhole_distort_then_undistort_round_trips() {
        let lens = sample_pinhole();
        for i in 0..9 {
            for j in 0..9 {
                let pixel = (
                    3264.0 * (i as f64 + 0.5) / 9.0,
                    2448.0 * (j as f64 + 0.5) / 9.0,
                );
                let (u, v) = lens.undistort_pixel(pixel).unwrap();
                let normalized = ((u - 1684.0) / 1700.0, (v - 1222.0) / 1620.0);
                let back = lens.distort_point(normalized);
                assert!((back.0 - pixel.0).abs() < 1e-4 && (back.1 - pixel.1).abs() < 1e-4);
            }
        }
    }

    #[test]
    fn fisheye_distort_then_undistort_round_trips_out_to_75_degrees() {
        let lens = sample_fisheye();
        for step in 0..=15 {
            let theta = (step as f64 * 5.0).to_radians();
            for phi_step in 0..8 {
                let phi = phi_step as f64 * std::f64::consts::FRAC_PI_4 + 0.3;
                let r = theta.tan();
                let normalized = (r * phi.cos(), r * phi.sin());
                let pixel = lens.distort_point(normalized);
                let (u, v) = lens.undistort_pixel(pixel).unwrap();
                let expected = (normalized.0 * 900.0 + 1632.0, normalized.1 * 900.0 + 1224.0);
                assert!(
                    (u - expected.0).abs() < 1e-4,
                    "theta {step}: {u} vs {}",
                    expected.0
                );
                assert!(
                    (v - expected.1).abs() < 1e-4,
                    "theta {step}: {v} vs {}",
                    expected.1
                );
            }
        }
    }

    #[test]
    fn fisheye_rejects_rays_past_89_degrees() {
        let lens = FisheyeLens {
            focal_px: [100.0, 100.0],
            center_px: [0.0, 0.0],
            distortion: [0.0; 4],
        };
        // theta_d = 1.6 rad is 91.7 degrees with no distortion.
        assert!(lens.undistort_pixel((160.0, 0.0)).is_none());
    }

    #[test]
    fn bed_points_project_and_come_back() {
        // The lens inverse stops at 1e-5 px, which is about 2e-6 mm at this scale.
        let tilt = 20.0_f64.to_radians();
        let mut pose = CameraPose {
            // Looking straight down is a half turn about x; the tilt adds to it.
            rotation: [std::f64::consts::PI + tilt, 0.0, 0.0],
            translation_mm: [0.0; 3],
        };
        // Camera centre at (150, 150, 300) in bed coordinates: t = -R * C.
        let r = pose.rotation_matrix();
        let c = [150.0, 150.0, 300.0];
        for row in 0..3 {
            pose.translation_mm[row] = -(r[row][0] * c[0] + r[row][1] * c[1] + r[row][2] * c[2]);
        }
        let lenses = [
            LensModel::Pinhole(sample_pinhole()),
            LensModel::Fisheye(sample_fisheye()),
        ];
        for lens in lenses {
            for i in 0..10 {
                for j in 0..10 {
                    let bed = (300.0 * i as f64 / 9.0, 300.0 * j as f64 / 9.0);
                    let pixel = project_bed_point(&lens, &pose, bed).unwrap();
                    let back = bed_point_from_pixel(&lens, &pose, pixel).unwrap();
                    assert!(
                        (back.0 - bed.0).abs() < 1e-5 && (back.1 - bed.1).abs() < 1e-5,
                        "{lens:?} {bed:?} {back:?}"
                    );
                }
            }
        }
        // The point straight below the camera centre lands on the image centre
        // for an untilted camera.
        let flat = CameraPose {
            rotation: [std::f64::consts::PI, 0.0, 0.0],
            translation_mm: [-150.0, 150.0, 300.0],
        };
        let lens = LensModel::Pinhole(sample_pinhole());
        let px = project_bed_point(&lens, &flat, (150.0, 150.0)).unwrap();
        assert!((px.0 - 1684.0).abs() < 1e-9 && (px.1 - 1222.0).abs() < 1e-9);
    }

    #[test]
    fn points_behind_the_camera_do_not_project() {
        let pose = CameraPose {
            rotation: [0.0; 3],
            translation_mm: [0.0, 0.0, -10.0],
        };
        assert!(
            project_bed_point(&LensModel::Pinhole(sample_pinhole()), &pose, (0.0, 0.0)).is_none()
        );
    }

    #[test]
    fn alignments_saved_before_pattern_fits_load_unchanged() {
        let bsl = serde_json::json!({
            "centered_bed_mm": [170.0, 170.0],
            "transform": {"scale": 0.1, "rotation_deg": 0.5, "translation_x": 3.0, "translation_y": 4.0},
            "image_warp": {
                "output_width_px": 1600,
                "output_height_px": 1600,
                "homography": [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
                "radial_coefficient": 0.0,
                "pinhole_lens": {
                    "focal_px": [1700.0, 1620.0],
                    "center_px": [1684.0, 1222.0],
                    "distortion": [-0.3, 0.1, 0.001, 0.0, -0.02]
                }
            },
            "image_width_px": 3264,
            "image_height_px": 2448,
            "rmse_mm": 0.2,
            "quality_score": 0.9,
            "solved_at": "2026-12-01T00:00:00Z",
            "source": "solved_points"
        });
        let radial = serde_json::json!({
            "transform": {"scale": 1.0, "rotation_deg": 0.0, "translation_x": 0.0, "translation_y": 0.0},
            "image_warp": {
                "output_width_px": 800,
                "output_height_px": 600,
                "homography": [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
                "radial_coefficient": -0.1
            },
            "image_width_px": 1920,
            "image_height_px": 1080,
            "rmse_mm": 0.3,
            "quality_score": 0.8,
            "solved_at": "2026-06-01T00:00:00Z",
            "source": "manual_adjust"
        });
        for json in [bsl, radial] {
            let alignment: CameraAlignment = serde_json::from_value(json.clone()).unwrap();
            assert!(alignment.pattern_fit.is_none());
            assert_eq!(serde_json::to_value(&alignment).unwrap(), json);
        }
    }

    #[test]
    fn pattern_source_and_fit_round_trip() {
        let alignment = CameraAlignment {
            centered_bed_mm: None,
            transform: SimilarityTransform::default(),
            image_warp: None,
            image_width_px: Some(3264),
            image_height_px: Some(2448),
            rmse_mm: 0.1,
            quality_score: 0.95,
            solved_at: "2026-12-11T00:00:00Z".to_string(),
            source: CameraAlignmentSource::Pattern,
            pattern_fit: Some(PatternFit {
                factory_lens: false,
                lens: LensModel::Fisheye(sample_fisheye()),
                pose: CameraPose {
                    rotation: [3.0, 0.1, 0.0],
                    translation_mm: [-150.0, 150.0, 300.0],
                },
                measured_area_mm: [10.0, 20.0, 280.0, 260.0],
                typical_error_mm: 0.1,
                worst_error_mm: 0.4,
                point_count: 81,
                calibration_thickness_mm: 0.0,
                constant_working_distance: None,
                surface_height_mm: 0.0,
            }),
        };
        let json = serde_json::to_string(&alignment).unwrap();
        assert!(json.contains("\"source\":\"pattern\""));
        assert!(json.contains("\"kind\":\"fisheye\""));
        // A fit on the pattern's own surface is written as it always was.
        assert!(!json.contains("surface_height_mm"));
        assert!(!json.contains("calibration_thickness_mm"));
        assert!(!json.contains("constant_working_distance"));
        let restored: CameraAlignment = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, alignment);

        let mut raised = alignment;
        let fit = raised.pattern_fit.as_mut().unwrap();
        fit.calibration_thickness_mm = 6.35;
        fit.constant_working_distance = Some(false);
        fit.surface_height_mm = 12.5;
        let json = serde_json::to_string(&raised).unwrap();
        assert!(json.contains("\"surface_height_mm\":12.5"));
        let restored: CameraAlignment = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, raised);
    }

    #[test]
    fn a_raised_pose_sees_a_bed_point_where_the_point_above_it_was() {
        // Camera 300 mm over the bed, looking straight down.
        let pose = CameraPose {
            rotation: [std::f64::consts::PI, 0.0, 0.0],
            translation_mm: [-150.0, 100.0, 300.0],
        };
        assert!((pose.height_above_bed_mm() - 300.0).abs() < 1e-9);
        let raised = pose.raised(30.0).unwrap();
        assert!((raised.height_above_bed_mm() - 270.0).abs() < 1e-9);
        assert_eq!(pose.raised(0.0), Some(pose));
        for refused in [-0.1, f64::NAN, f64::INFINITY, 240.0, 300.0] {
            assert_eq!(pose.raised(refused), None, "{refused}");
        }
    }
}
