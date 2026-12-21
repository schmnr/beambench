import type { Project } from './project';

export type CameraBackendKind = 'mock_snapshot' | 'native' | 'network_http';

export interface NetworkCameraProbeResult {
  width_px: number;
  height_px: number;
  media_type: string;
}

export interface CameraDeviceInfo {
  camera_id: string;
  display_name: string;
  backend_kind: CameraBackendKind;
  available: boolean;
  width_px: number;
  height_px: number;
  status_text: string;
  legacy_camera_ids?: string[];
}

export interface CameraProfileConfig {
  display_name?: string | null;
  calibration?: CameraCalibration | null;
  alignment?: CameraAlignment | null;
}

export interface SimilarityTransform {
  scale: number;
  rotation_deg: number;
  translation_x: number;
  translation_y: number;
}

export interface CalibrationPoint {
  image_x: number;
  image_y: number;
  reference_x: number;
  reference_y: number;
}

export interface CalibrationPointSet {
  image_width_px: number;
  image_height_px: number;
  points: CalibrationPoint[];
}

export interface CameraCalibration {
  image_width_px: number;
  image_height_px: number;
  transform: SimilarityTransform;
  rmse_px: number;
  quality_score: number;
  solved_at: string;
}

export interface CalibrationSolveResult {
  calibration: CameraCalibration;
  point_count: number;
}

export interface AlignmentPoint {
  camera_x: number;
  camera_y: number;
  workspace_x_mm: number;
  workspace_y_mm: number;
}

export interface AlignmentPointSet {
  points: AlignmentPoint[];
}

export type CameraAlignmentSource = 'solved_points' | 'manual_adjust' | 'pattern';

export interface PinholeLens {
  focal_px: [number, number];
  center_px: [number, number];
  distortion: [number, number, number, number, number];
}

export interface FisheyeLens {
  focal_px: [number, number];
  center_px: [number, number];
  /** Equidistant fisheye k1..k4. */
  distortion: [number, number, number, number];
}

export type LensModel =
  | ({ kind: 'pinhole' } & PinholeLens)
  | ({ kind: 'fisheye' } & FisheyeLens);

export interface CameraPose {
  /** Axis-angle rotation in radians. Camera coordinates = R * bed_point + t. */
  rotation: [number, number, number];
  translation_mm: [number, number, number];
}

export interface PatternFit {
  factory_lens?: boolean;
  /** The pose is measured at the top of this board. Omitted on older line-ups. */
  calibration_thickness_mm?: number;
  /** Older line-ups default to constant distance on centred-field machines. */
  constant_working_distance?: boolean;
  lens: LensModel;
  pose: CameraPose;
  /**
   * x, y, width, height in mm: work-area mm, or on centred-field (BSL)
   * profiles field mm (with `centered_bed_mm`), the field being centred on the work area.
   */
  measured_area_mm: [number, number, number, number];
  typical_error_mm: number;
  worst_error_mm: number;
  point_count: number;
  /** Material thickness the saved picture correction was solved for. Left out when 0. */
  surface_height_mm?: number;
}

export interface CameraImageWarp {
  output_width_px: number;
  output_height_px: number;
  homography: [number, number, number, number, number, number, number, number, number];
  radial_coefficient: number;
  pinhole_lens?: PinholeLens | null;
  fisheye_lens?: FisheyeLens | null;
}

export interface CameraAlignment {
  centered_bed_mm?: [number, number] | null;
  transform: SimilarityTransform;
  image_warp?: CameraImageWarp | null;
  image_width_px?: number;
  image_height_px?: number;
  rmse_mm: number;
  quality_score: number;
  solved_at: string;
  source?: CameraAlignmentSource;
  pattern_fit?: PatternFit | null;
}

/** The ring pattern placed on the canvas for the camera line-up. */
export interface CameraPatternPlaced {
  project: Project;
  layer_id: string;
  ring_count: number;
  /** Something to fix before the burn, shown as information. */
  notice?: string | null;
}

export type PatternPixel = [number, number];
export type PatternSolution =
  | { alignment: CameraAlignment; pixels: PatternPixel[] }
  // A cropped grid may allow manual marks without a reliable zoom target.
  | { found: number; total: number; centre: PatternPixel | null; can_mark?: boolean };

export interface CameraFrameHandle {
  handle_id: string;
  file_path: string;
  width_px: number;
  height_px: number;
  media_type: string;
  captured_at: string;
}

export interface CameraOverlayState {
  centered_bed_mm?: [number, number] | null;
  selected_camera_id: string | null;
  frame: CameraFrameHandle | null;
  calibration: CameraCalibration | null;
  alignment: CameraAlignment | null;
  overlay_ready: boolean;
}

export type CameraOverlayStatus =
  | 'no_frame'
  | 'unsaved_changes'
  | 'adjusting_overlay'
  | 'preview_fitted_to_bed'
  | 'saved_alignment'
  | 'no_alignment';

export interface CameraOverlayDisplayState {
  overlay_visible: boolean;
  overlay_opacity: number;
  draft_overlay_transform: SimilarityTransform | null;
  draft_base_transform: SimilarityTransform | null;
  draft_dirty: boolean;
  overlay_adjust_mode: boolean;
  effective_transform: SimilarityTransform | null;
  status: CameraOverlayStatus;
}

export interface CameraArtifactInfo {
  path: string;
  temporary: boolean;
  bytes: number;
}

export interface CameraAgentState {
  centered_bed_mm?: [number, number] | null;
  schema_version: number;
  selected_camera_id: string | null;
  frame: CameraFrameHandle | null;
  calibration: CameraCalibration | null;
  alignment: CameraAlignment | null;
  overlay_ready: boolean;
  frontend_bridge_connected?: boolean;
  display: CameraOverlayDisplayState;
  latest_capture: CameraArtifactInfo | null;
  latest_render: CameraArtifactInfo | null;
}
