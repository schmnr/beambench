// --- Geometry (self-contained for frontend use) ---

export interface Point2D {
  x: number;
  y: number;
}

export interface Bounds {
  min: Point2D;
  max: Point2D;
}

export interface Transform2D {
  a: number;
  b: number;
  c: number;
  d: number;
  tx: number;
  ty: number;
}

// --- Layer types ---

// Serialized operation values, not the list of choices in the layer Mode control.
// Current modes are Line, Fill, Offset Fill and Image when applicable. Legacy
// Cut/Score entries use Line's settings surface; Tool marks a non-output layer.
export type OperationType = 'image' | 'line' | 'fill' | 'offset_fill' | 'score' | 'cut' | 'tool';
export type AlignmentType = 'left' | 'right' | 'top' | 'bottom' | 'centers_xy' | 'centers_v' | 'centers_h';
export type DistributionDirection = 'v_spaced' | 'v_centered' | 'h_spaced' | 'h_centered';
export type FlipAxis = 'horizontal' | 'vertical';
export type MoveTogetherAxis = 'horizontal' | 'vertical';
export type SameSizeAxis = 'width' | 'height';
export type DockDirection = 'left' | 'right' | 'up' | 'down';
export interface DockOptions {
  moveAsGroup: boolean;
  lockInnerObjects: boolean;
  paddingMm: number;
}
export interface NestOptions {
  paddingMm: number;
  allowRotation: boolean;
  allowMirror: boolean;
  lockInnerObjects: boolean;
  timeLimitMs: number;
  rotationStepDeg: number;
}
export interface NestResult {
  targetContainerId: string;
  placedObjectIds: string[];
  unplacedObjectIds: string[];
  utilization: number;
  elapsedMs: number;
}
export interface NestError {
  code:
    | 'no_container'
    | 'no_parts'
    | 'unplaced'
    | 'unsupported_geometry'
    | 'cap_exceeded'
    | 'timeout'
    | 'cancelled'
    | 'engine_error';
  message: string;
  unplacedObjectIds?: string[];
}
export interface ResizeSlotsOptions {
  currentThicknessMm: number;
  newThicknessMm: number;
  toleranceMm: number;
  adjustSlotDepth?: boolean;
  adjustSlotWidth?: boolean;
  adjustTabHeight?: boolean;
}
export type BarcodeType =
  | 'code128'
  | 'code39'
  | 'code93'
  | 'codabar'
  | 'standard_2_of_5'
  | 'ean13'
  | 'ean8'
  | 'upc_a'
  | 'qr_code'
  | 'data_matrix'
  | 'pdf417';
export type QrErrorCorrection = 'low' | 'medium' | 'quartile' | 'high';

export interface BarcodeOptions {
  show_text?: boolean;
  qr_error_correction?: QrErrorCorrection;
  data_matrix_force_square?: boolean;
}

export type RasterMode =
  | 'grayscale'
  | 'threshold'
  | 'floyd_steinberg'
  | 'ordered_dither'
  | 'stucki'
  | 'jarvis'
  | 'sierra'
  | 'atkinson'
  | 'halftone'
  | 'newsprint'
  | 'sketch'
  /** Sliced depth engraving of a height picture on GRBL gantries and galvos. */
  | 'depth_map';

/** The cleanup pass a sliced depth engraving runs between its main passes. */
export interface DepthCleanup {
  every_n_passes: number;
  whole_image: boolean;
  speed_mm_min: number;
  power_percent: number;
  /** Unset uses the layer's own frequency. */
  frequency_khz?: number | null;
  /** Unset uses the layer's own pulse width. */
  pulse_width_ns?: number | null;
  line_interval_mm: number;
}

export type OffsetFillGroupingMode =
  | 'all_shapes_at_once'
  | 'groups_together'
  | 'shapes_individually';

export type FillGroupingMode = OffsetFillGroupingMode;

export interface RasterSettings {
  dpi: number;
  mode: RasterMode;
  scan_angle: number;
  bidirectional: boolean;
  overscan_mm: number;
  passes: number;
  line_interval_mm: number;
  crosshatch: boolean;
  flood_fill: boolean;
  angle_passes: number;
  angle_increment_deg: number;
  pass_through: boolean;
  halftone_cells_per_inch: number;
  halftone_angle_deg: number;
  newsprint_angle_deg: number;
  newsprint_frequency: number;
  /** Layer-level invert (negative image). Applied after per-object adjustments and before dithering. */
  invert: boolean;
  /** Layer-level dot-width correction in mm. Trims both ends of threshold runs. */
  dot_width_correction_mm: number;
  /** Ramp length in mm. Applied by emitter/preview as power ramp-in/ramp-out. */
  ramp_length_mm: number;
  /** Number of passes of a sliced depth engraving. Unset means 100. */
  depth_layers?: number;
  /** The pass a sliced depth engraving starts at. Unset means 1. */
  depth_start_layer?: number;
  depth_cleanup?: DepthCleanup | null;
  /** How far the focus is lowered after each pass of a sliced depth engraving, in mm. Unset means 0. */
  depth_focus_step_mm?: number;
  /** Degrees a fill's hatch turns further with every round of global passes. Unset means 0. */
  round_angle_step_deg?: number;
  /** How standard Fill shapes are grouped when rasterizing. Unset means all_shapes_at_once. */
  fill_grouping_mode?: FillGroupingMode;
}

export interface VectorSettings {
  passes: number;
  perforation_enabled: boolean;
  perforation_on_ms: number;
  perforation_off_ms: number;
  /** Physical lengths take precedence. Omitted on timed cuts and older projects. */
  perforation_lengths_mm?: { on: number; off: number } | null;
  kerf_offset_mm?: number;
  tab_count?: number;
  tab_width_mm?: number;
  offset_overlap_mm?: number;
  offset_outward?: boolean;
  offset_fill_grouping_mode?: OffsetFillGroupingMode;
  overcut_mm?: number;
  lead_in_enabled?: boolean;
  lead_in_length_mm?: number;
  lead_in_angle_deg?: number;
  lead_in_arc?: boolean;
  lead_out_enabled?: boolean;
  lead_out_length_mm?: number;
  lead_out_angle_deg?: number;
  start_pause_ms?: number;
  end_pause_ms?: number;
  dot_mode_enabled?: boolean;
  dot_time_ms?: number;
  dot_spacing_mm?: number;
}

export interface GalvoEntrySettings {
  source_id?: string | null;
  frequency_khz?: number | null;
  pulse_width_ns?: number | null;
  /** This entry's own timing. Absent means the machine's. Values left out are the built-in ones. */
  timing?: Partial<GalvoTiming> | null;
  wobble?: GalvoWobble | null;
  /** Seconds to hold still, laser off, before the entry's first mark. Absent or 0 is no wait. */
  wait_before_s?: number | null;
  /** Seconds to hold still, laser off, after the entry's last mark. Absent or 0 is no wait. */
  wait_after_s?: number | null;
}

/** Mirror and laser timing of a galvo machine. Delays are whole microseconds. */
export interface GalvoTiming {
  /** Speed of a move with the laser off. */
  jump_speed_mm_min: number;
  /** Settling time after a short jump. */
  jump_delay_short_us: number;
  /** Settling time after a jump longer than `jump_delay_long_distance_mm`. */
  jump_delay_long_us: number;
  jump_delay_long_distance_mm: number;
  /** Wait between starting a mark and switching the laser on. */
  laser_on_delay_us: number;
  /** Wait between ending a mark and switching the laser off. */
  laser_off_delay_us: number;
  /** Wait once the last mark of a job has run. Has no control. */
  mark_end_delay_us: number;
  /** Wait after the last mark of every stroke, before the next jump. */
  stroke_end_delay_us: number;
  /** Wait at each corner inside a continuous mark. */
  polygon_delay_us: number;
}

/** Small overlapping circles traced along a line, to widen the mark. */
export interface GalvoWobble {
  enabled: boolean;
  /** Diameter of each circle. */
  diameter_mm: number;
  /** Distance between successive circle centres along the path. */
  step_mm: number;
}

/**
 * M4: clipboard payload shape for `paste_layer_entries` — mirrors `CutEntry` minus `id`.
 *
 * The backend mints fresh `CutEntryId`s for each entry on every paste, so a single clipboard
 * can be pasted onto N target layers without aliasing.
 */
export type LayerPowerMode = 'inherit' | 'dynamic_m4' | 'constant_m3';

/** Which tube of a two-tube laser burns a cut entry. */
export type LaserTube = 'first' | 'second' | 'both';

/** The second tube's own powers while both burn. A minimum of 0 is "not set". */
export interface SecondTubePower {
  power_percent: number;
  power_min_percent: number;
}

export interface LaserTubeSettings {
  tube: LaserTube;
  /** Absent: the second tube follows the entry's own powers. */
  second?: SecondTubePower | null;
}

export interface CutEntryTemplate {
  galvo?: GalvoEntrySettings | null;
  gcode_source_id?: string | null;
  laser_tube?: LaserTubeSettings | null;
  inactive_tube_power?: SecondTubePower | null;
  operation: OperationType;
  speed_mm_min: number;
  power_percent: number;
  raster_settings: RasterSettings | null;
  vector_settings: VectorSettings | null;
  air_assist: boolean;
  power_min_percent: number;
  z_offset_mm: number;
  z_step_per_pass_mm?: number;
  power_mode?: LayerPowerMode | null;
  gcode_prefix: string;
  gcode_suffix: string;
  output_enabled: boolean;
}

/**
 * M4: batch toggle mode for layer enabled/visible operations.
 * `OnlyThisOn` powers the row-menu "Disable/Hide all but this one" actions.
 */
export type LayerBatchToggle =
  | { kind: 'all_on' }
  | { kind: 'all_off' }
  | { kind: 'invert' }
  | { kind: 'only_this_on'; keep: string }
  | { kind: 'only_galvo_source'; project_id: string; profile_id: string; source_id: string };

export interface CutEntry {
  galvo?: GalvoEntrySettings | null;
  gcode_source_id?: string | null;
  laser_tube?: LaserTubeSettings | null;
  inactive_tube_power?: SecondTubePower | null;
  id: string;
  operation: OperationType;
  speed_mm_min: number;
  power_percent: number;
  raster_settings: RasterSettings | null;
  vector_settings: VectorSettings | null;
  air_assist: boolean;
  power_min_percent: number;
  z_offset_mm: number;
  z_step_per_pass_mm?: number;
  power_mode?: LayerPowerMode | null;
  gcode_prefix: string;
  gcode_suffix: string;
  output_enabled: boolean;
}

export interface CutEntryPatch {
  galvo?: GalvoEntrySettings | null;
  gcode_source_id?: string | null;
  laser_tube?: LaserTubeSettings | null;
  id?: string;
  operation?: OperationType;
  speed_mm_min?: number;
  power_percent?: number;
  raster_settings?: RasterSettings | null;
  vector_settings?: VectorSettings | null;
  air_assist?: boolean;
  power_min_percent?: number;
  z_offset_mm?: number;
  z_step_per_pass_mm?: number;
  power_mode?: LayerPowerMode | null;
  gcode_prefix?: string;
  gcode_suffix?: string;
  output_enabled?: boolean;
}

export interface Layer {
  id: string;
  name: string;
  entries: CutEntry[];
  enabled: boolean;
  order_index: number;
  color_tag: string;
  visible: boolean;
  is_tool_layer: boolean;
  /** Design-only opacity for layers whose operation uses a filled appearance. */
  fill_opacity?: number;
  /** Rounds a galvo job repeats the whole set of sub-layers. Absent means 1. */
  global_passes?: number;
  /** How far the focus is lowered after each of those rounds, in mm. Absent means 0. */
  focus_step_mm?: number;
  /** Set on the layer holding the camera line-up pattern. */
  camera_pattern?: PatternLayoutTag | null;
}

/** What the camera line-up needs to number a placed pattern's rings. */
export interface PatternLayoutTag {
  /** Absent on the original three-key layout. */
  key_count?: number;
  pitch_mm: number;
  cols: number;
  rows: number;
}

/** Layer state at copy time, before paste retargets the object's layer_id. */
export interface ClipboardImageLayer {
  layer: Layer;
  object_ids: string[];
}

export interface LayerPatch {
  name?: string;
  enabled?: boolean;
  visible?: boolean;
  color_tag?: string;
  fill_opacity?: number;
  global_passes?: number;
  focus_step_mm?: number;
}

// --- Raster adjustments ---

// backend `RasterAdjustments` marks all fields non-optional with
// `#[serde(default)]` so they're always present in the serialized payload.
// The frontend mirror must match — do NOT mark fields optional or consumers
// will inject holes the backend never produces.
export interface RasterAdjustments {
  brightness: number;
  contrast: number;
  gamma: number;
  invert: boolean;
  threshold: number;
  saturation: number;
  sharpen: number;
  edge_enhance: boolean;
  enhance_radius: number;
  enhance_amount: number;
  enhance_denoise: number;
}

export interface GcodeLine {
  line_number: number;
  raw: string;
  command: string | null;
  commands?: string[];
  errors?: string[];
  params: Record<string, number>;
}

// --- Tab anchors ---

export interface TabAnchor {
  subpath_index: number;
  position: number;
}

export type AutoTabMode =
  | { kind: 'even_spacing'; spacing_mm: number }
  | { kind: 'fixed_count'; count: number };

// --- Variable text ---

export interface VariableTextSource {
  csvPath: string | null;
  csvData: string[][];
  fieldDefaults: Record<string, string>;
  current?: number;
  currentRow?: number;
  start?: number;
  end?: number;
  advanceBy?: number;
  autoAdvance?: boolean;
  totalCopies: number;
  /** The last number of a serial that advances after each job. Unset: no end. */
  last?: number | null;
}

export type VariableTextMode =
  | 'normal'
  | 'serial_number'
  | 'date_time'
  | 'merge_csv'
  | 'cut_setting';

export interface VariableTextConfig {
  template: string;
  mode?: VariableTextMode | null;
  offset?: number | null;
  source: VariableTextSource;
}

// --- Array result ---

export interface ArrayResult {
  createdIds: string[];
  groupId: string | null;
}

// --- Object types ---

export type ShapeKind = 'rectangle' | 'ellipse';
export type TextAlignment = 'left' | 'center' | 'right';
export type TextAlignmentV = 'top' | 'middle' | 'bottom';
export type TextLayoutMode = 'straight' | 'bend' | 'path';
export type TextTransformStyle = 'none' | 'arch' | 'rise' | 'wave' | 'flag' | 'angle' | 'circle';
export type TextCirclePlacement = 'top_outside' | 'top_inside' | 'bottom_outside' | 'bottom_inside';
export type TextFontSource = 'system' | 'shx' | 'bundled_fallback';
export type GuideAxis = 'horizontal' | 'vertical';
export type ImageMaskPolarity = 'keep_inside' | 'keep_outside';

export interface ImageMaskRef {
  object_id: string;
  polarity: ImageMaskPolarity;
}

export type ObjectData =
  | { type: 'raster_image'; asset_key: string; original_width_px: number; original_height_px: number; adjustments?: RasterAdjustments; masks?: ImageMaskRef[] }
  | { type: 'vector_path'; path_data: string; closed: boolean; ruler_guide_axis?: GuideAxis | null }
  | { type: 'shape'; kind: ShapeKind; width: number; height: number; corner_radius: number }
  | { type: 'star'; points: number; bulge: number; ratio: number; dual_radius: boolean; ratio2: number | null; corner_radius: number; corner_radii: number[] }
  | { type: 'text'; content: string; font_family: string; font_size_mm: number; alignment: TextAlignment; alignment_v: TextAlignmentV; bold: boolean; italic: boolean; upper_case: boolean; welded: boolean; h_spacing: number; v_spacing: number; on_path: boolean; path_offset: number; distort: boolean; layout_mode: TextLayoutMode; rtl: boolean; bend_radius: number; transform_style: TextTransformStyle; transform_curve: number; circle_placement: TextCirclePlacement; max_width?: number | null; squeeze: boolean; ignore_empty_vars: boolean; resolved_font_source?: TextFontSource | null; resolved_font_key?: string | null; resolved_path_data?: string | null; missing_font: boolean; missing_glyphs?: string[]; guide_path_id?: string | null; variable_text?: VariableTextConfig }
  | { type: 'polygon'; sides: number; radius: number }
  | {
    type: 'barcode';
    barcode_type: BarcodeType;
    /** With a serial setup this is its current value, kept by the backend. */
    data: string;
    width: number;
    height: number;
    options?: BarcodeOptions;
    variable_text?: VariableTextConfig | null;
  }
  | { type: 'group'; children: string[] }
  | { type: 'virtual_clone'; source_id: string };

export interface StartPointEdit {
  subpathIndex: number;
  originalStartCurrentIdx: number;
  reversed: boolean;
  vDisplay: number;
  normalized: boolean;
}

export interface ProjectObject {
  id: string;
  name: string;
  visible: boolean;
  locked: boolean;
  transform: Transform2D;
  bounds: Bounds;
  layer_id: string;
  z_index: number;
  data: ObjectData;
  lock_aspect_ratio: boolean;
  /** Per-object transform permissions; absent only in legacy project data. */
  transform_locks?: TransformLocks;
  power_scale: number;
  priority: number;
  created_at: string;
  tabs?: TabAnchor[];
  start_point_edits?: StartPointEdit[];
}

// --- Workspace ---

export type WorkspaceOrigin = 'top_left' | 'top_right' | 'bottom_left';

export interface Workspace {
  bed_width_mm: number;
  bed_height_mm: number;
  origin: WorkspaceOrigin;
}

// --- Asset types ---

export type AssetMediaType = 'png' | 'jpeg' | 'svg' | 'bmp' | 'gif' | 'tiff' | 'webp' | 'tga' | 'dxf' | 'ai' | 'pdf' | 'eps';

export interface Asset {
  id: string;
  original_filename: string;
  media_type: AssetMediaType;
  byte_size: number;
  width_px: number | null;
  height_px: number | null;
  source_path?: string | null;
}

// --- Job & transform types ---

export type StartFromMode = 'absolute_coords' | 'user_origin' | 'current_position';
export type AnchorPoint = 'top_left' | 'top_center' | 'top_right' | 'center_left' | 'center' | 'center_right' | 'bottom_left' | 'bottom_center' | 'bottom_right';
// backend `TransformLocks` has all fields non-optional `bool` with
// a Default that sets every lock enabled. The frontend mirror must match.
export interface TransformLocks {
  move_enabled: boolean;
  size_enabled: boolean;
  rotate_enabled: boolean;
  shear_enabled: boolean;
}

export interface CutSettings {
  operation: OperationType;
  speed_mm_min: number;
  power_percent: number;
  power_min_percent?: number;
  passes: number;
  air_assist?: boolean;
  z_offset_mm?: number;
  gcode_source_id?: string | null;
}

export type FinishPosition = 'origin' | 'dont_move' | 'custom_xy';

export type DirectionOrder =
  | 'none'
  | 'top_down'
  | 'bottom_up'
  | 'left_right'
  | 'right_left';

// Stable sort criteria used by the optimization ordering pass. These are
// criteria inside one ordering pass, not separate optimizer passes.
export type OptimizationOrderKey = 'layer' | 'group' | 'priority';

// Mirrors the Rust `beambench_core::ProjectOptimization` struct.
// Every field travels with the project file (on disk, via
// `Project.optimization`). Runtime-only state (`current_position`) lives
// on a separate `OptimizationRuntime` overlay server-side and never
// crosses this interface.
export interface ProjectOptimization {
  enabled: boolean;
  ordering: OptimizationOrderKey[];

  // Per-shape ordering
  inner_first: boolean;
  direction_order: DirectionOrder;

  // Travel
  reduce_travel: boolean;
  hide_backlash: boolean;
  reduce_direction_changes: boolean;

  // Per-cut start point
  choose_best_start: boolean;
  choose_corners: boolean;
  choose_best_direction: boolean;

  // Cleanup
  remove_overlapping: boolean;
  cut_shared_edges?: boolean;
  remove_overlap_tolerance_mm: number;

  // Output positioning
  start_point_x: number | null;
  start_point_y: number | null;
  finish_position: FinishPosition;
  finish_x: number | null;
  finish_y: number | null;
}

/// Patch shape for `project::set_optimization`. Every field is optional;
/// only fields present in the patch cross IPC. Matches the Rust
/// `beambench_core::ProjectOptimizationPatch` wire contract and
/// `#[serde(skip_serializing_if = "Option::is_none")]` rule — callers
/// should drop `undefined` keys before serializing.
///
/// Nullable fields use `FieldValue | null` at the optional level rather
/// than the outer-Some / inner-Option nesting Rust uses, because an
/// explicit `null` across JSON round-trips is the natural way to
/// express "set this nullable field to null" from TS.
export interface ProjectOptimizationPatch {
  enabled?: boolean;
  ordering?: OptimizationOrderKey[];
  inner_first?: boolean;
  direction_order?: DirectionOrder;
  reduce_travel?: boolean;
  hide_backlash?: boolean;
  reduce_direction_changes?: boolean;
  choose_best_start?: boolean;
  choose_corners?: boolean;
  choose_best_direction?: boolean;
  remove_overlapping?: boolean;
  cut_shared_edges?: boolean;
  remove_overlap_tolerance_mm?: number;
  start_point_x?: number | null;
  start_point_y?: number | null;
  finish_position?: FinishPosition;
  finish_x?: number | null;
  finish_y?: number | null;
}

/// Server-provided default that matches `ProjectOptimization::default()`
/// in beambench-core. Used when constructing a baseline for store
/// initialization before a project has been loaded.
export const DEFAULT_PROJECT_OPTIMIZATION: ProjectOptimization = {
  enabled: true,
  ordering: ['layer', 'priority'],
  inner_first: false,
  direction_order: 'none',
  reduce_travel: false,
  hide_backlash: false,
  reduce_direction_changes: false,
  choose_best_start: false,
  choose_corners: false,
  choose_best_direction: false,
  remove_overlapping: false,
  cut_shared_edges: false,
  remove_overlap_tolerance_mm: 0.05,
  start_point_x: null,
  start_point_y: null,
  finish_position: 'origin',
  finish_x: null,
  finish_y: null,
};

// --- Machine Profile Snapshot ---

export interface MachineProfileSnapshot {
  profile_id: string;
  profile_name: string;
  bed_width_mm: number;
  bed_height_mm: number;
  max_speed_mm_min: number;
}

// --- Project ---

export interface ProjectMetadata {
  format_version: string;
  app_version: string;
  project_id: string;
  project_name: string;
  created_at: string;
  modified_at: string;
}

export interface Project {
  metadata: ProjectMetadata;
  workspace: Workspace;
  layers: Layer[];
  objects: ProjectObject[];
  assets: Asset[];
  machine_profile_id: string | null;
  machine_profile_snapshot: MachineProfileSnapshot | null;
  dirty?: boolean;
  notes: string;
  start_from: StartFromMode;
  job_origin: AnchorPoint;
  user_origin: [number, number] | null;
  origin_guide?: string | null;
  transform_locks: TransformLocks;
  /// Persisted optimization settings. Mirrors the Rust
  /// `Project.optimization` field.
  optimization: ProjectOptimization;
  /// M3: material thickness in mm. Used by Focus Test in `AbsoluteWorkCoord` mode as the Z
  /// reference. Optional — Focus Test live actions are gated when this is `null` and absolute
  /// mode is selected.
  material_height_mm?: number | null;
  /// Parts counting for production work. Absent while "Count parts" is off.
  production?: ProductionRun | null;
  /** Cylinder correction for galvo lasers. Absent until it is first used. */
  cylinder_correction?: CylinderCorrection | null;
}

/** How many parts this project has finished and how many are wanted (0: no target). */
export interface ProductionRun {
  parts_done: number;
  parts_wanted: number;
  /** Laser time of the parts counted so far, in milliseconds. */
  laser_ms?: number;
}

/**
 * Marking flat artwork on a round object that stays still under a galvo
 * lens. Mirrors the Rust `CylinderCorrection`.
 */
export interface CylinderCorrection {
  enabled: boolean;
  diameter_mm: number;
  /** The artwork axis the surface curves along. */
  axis: 'x' | 'y';
  /** The inside of a ring instead of the outside of a round object. */
  concave: boolean;
}

export const CYLINDER_DIAMETER_MIN_MM = 3;
export const CYLINDER_DIAMETER_MAX_MM = 2000;
export const DEFAULT_CYLINDER_CORRECTION: CylinderCorrection = {
  enabled: false,
  diameter_mm: 75,
  axis: 'x',
  concave: false,
};

/** What the Laser panel shows beside cylinder correction. */
export interface CylinderStatus {
  /** How far each side of the centre line artwork may reach. */
  reach_limit_mm: number;
  /** Where the centre line crosses the curving axis, in drawing coordinates. */
  centre_line_mm: number;
  /** How far the artwork that would be sent reaches; null with nothing to send. */
  reach_mm: number | null;
  /** How far out of focus the surface is at that reach. */
  focus_drop_mm: number | null;
}
