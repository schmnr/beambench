import type { CameraAlignment, CameraCalibration, CameraProfileConfig } from './camera';
import type { CutEntry, GalvoEntrySettings, GalvoTiming } from './project';
import { defaultRasterSettings, defaultVectorSettings } from './cutEntryDefaults';

/** Machine connection and job control types — mirrors beambench-common/machine.rs */

export type SessionState =
  | 'disconnected'
  | 'connecting'
  | 'transport_open'
  | 'waiting_for_banner'
  | 'validating'
  | 'ready'
  | 'running'
  | 'paused'
  | 'alarm'
  | 'error';

export type MachineRunState =
  | 'idle'
  | 'run'
  | 'hold'
  | 'jog'
  | 'home'
  | 'alarm'
  | 'door'
  | 'sleep'
  | 'check'
  | 'unknown';

export interface MachinePosition {
  x: number;
  y: number;
  z: number;
}

export interface MachineStatus {
  run_state: MachineRunState;
  run_substate?: number;
  position_unavailable?: boolean;
  machine_position_unavailable?: boolean;
  work_position_unavailable?: boolean;
  machine_position: MachinePosition;
  work_position: MachinePosition;
  feed_rate: number;
  spindle_speed: number;
  spindle_enabled?: boolean;
  invalid_spindle_speed?: boolean;
  feed_override: number;
  spindle_override: number;
  rapid_override: number;
  pin_states: string;
}

export type JobState =
  | 'idle'
  | 'preparing'
  | 'ready_to_run'
  | 'running'
  | 'paused'
  | 'completed'
  | 'failed'
  | 'cancelled';

export interface JobProgressBucket {
  layer_id: string;
  cut_entry_id: string;
  segment_count: number;
}

export interface JobProgress {
  state: JobState;
  grbl_pause?: 'waiting' | 'door_open' | 'ready' | 'resuming';
  total_lines: number;
  queued_lines: number;
  sent_lines: number;
  acknowledged_lines: number;
  elapsed_secs: number;
  estimated_remaining_secs: number;
  buffer_fill_bytes: number;
  error_message?: string | null;
  buckets?: JobProgressBucket[];
  continuous_frame?: { id: string; finishing: boolean };
  /** The pass a sliced depth engraving is on. Absent for every other job. */
  /** `round` is set only while Global passes repeats the layer. */
  depth_pass?: { pass: number; total: number; round?: { round: number; of: number } | null };
  /** The source in the compiled job. The board does not report optical output. */
  planned_laser_source?: 'fiber' | 'diode';
  /** How many times lost lines were sent again. Absent when none were. */
  resent_line_batches?: number;
  /** The part this job makes while the project counts parts. `wanted` is 0 without a target. */
  part?: { number: number; wanted: number };
}

export interface PortInfo {
  port_name: string;
  description: string;
  manufacturer: string;
  vid: number | null;
  pid: number | null;
}

export type ControllerFamily = 'unknown' | 'gcode' | 'dsp' | 'galvo';

export type ControllerModel =
  | 'unknown'
  | 'grbl'
  | 'fluid_nc'
  | 'grbl_hal'
  | 'laser_pecker'
  | 'xtool_d1'
  | 'xtool_d1_pro'
  | 'xtool_m1'
  | 'xtool_v2'
  | 'marlin'
  | 'snapmaker'
  | 'smoothieware'
  | 'ruida'
  | 'lihuiyu_m2_nano'
  | 'trocen'
  | 'topwisdom'
  | 'ezcad2'
  | 'ezcad2_lite'
  | 'jcz_lmc'
  | 'bsl'
  | 'aliencell_wifi';

export type GrblFamilyDialect = 'unknown' | 'grbl' | 'fluid_nc' | 'grbl_hal';

export type GrblFamilyIdentityStatus =
  | 'unknown'
  | 'protocol_compatible'
  | 'provisional'
  | 'identified'
  | 'conflicting';

/** Redacted identity evidence categories; raw controller text is never carried here. */
export type GrblFamilyIdentityEvidence =
  | 'startup_banner'
  | 'protocol_signature'
  | 'controller_info_version'
  | 'firmware_identity_message';

export interface GrblFamilyIdentity {
  dialect: GrblFamilyDialect;
  status: GrblFamilyIdentityStatus;
  firmware_identity: string | null;
  firmware_version: string | null;
  evidence: GrblFamilyIdentityEvidence[];
}

export type ControllerProductTier =
  | 'unavailable'
  | 'internal'
  | 'experimental'
  | 'beta'
  | 'supported';

export type ControllerEvidenceState =
  | 'emulated'
  | 'hardware_observed'
  | 'community_validated'
  | 'lab_vendor_verified';

/** Known driver IDs; availability is reported separately by backend policy. */
export type ControllerDriverId =
  | 'grbl'
  | 'fluid_nc'
  | 'grbl_hal'
  | 'laser_pecker'
  | 'xtool_d1'
  | 'xtool_m1'
  | 'xtool_v2'
  | 'marlin'
  | 'snapmaker'
  | 'smoothieware'
  | 'ruida'
  | 'lihuiyu'
  | 'jcz_galvo'
  | 'aliencell_wifi'
  | 'unknown';

export type ExplicitControllerSelection =
  | { mode: 'known_driver'; driver: ControllerDriverId }
  | { mode: 'generic_grbl_compatible' }
  | { mode: 'unknown' };

export type ControllerSelection = { mode: 'auto_detect' } | ExplicitControllerSelection;

export interface PositiveControllerIdentity {
  family: ControllerFamily;
  model: ControllerModel;
  firmware_identity?: string | null;
  firmware_version?: string | null;
  evidence: string[];
}

export type DeviceFingerprintStrength = 'weak' | 'strong';

export interface DeviceFingerprint {
  schema_version: number;
  strength: DeviceFingerprintStrength;
  /** Backend-local digest; never send it in diagnostics, logs, or exports. */
  value: string;
}

export interface ControllerIdentityBinding {
  schema_version: number;
  family: ControllerFamily;
  model: ControllerModel;
  firmware_fingerprint: string;
}

/** Backend-local authorization state; never accept this object as UI authority. */
export interface FingerprintBoundControllerOverride {
  selection: ExplicitControllerSelection;
  detected_identity: ControllerIdentityBinding;
  transport_kind: TransportKind;
  fingerprint: DeviceFingerprint;
}

export type ControllerMismatchDecision =
  | 'use_detected'
  | 'continue_selected_experimentally'
  | 'cancel';

export type ControllerOverrideScope = 'session_only' | 'fingerprint_bound';

export type ControllerChoiceSource =
  | 'auto_detected'
  | 'known_driver_selection'
  | 'detected_driver_choice'
  | 'user_experimental_override'
  | 'remembered_override';

export type ControllerOverrideInvalidationReason =
  | 'selection_changed'
  | 'detected_identity_changed'
  | 'firmware_identity_changed'
  | 'transport_changed'
  | 'device_fingerprint_changed'
  | 'fingerprint_unavailable'
  | 'fingerprint_too_weak';

export type ControllerChoiceBlockReason =
  | 'unsupported_driver'
  | 'unsupported_transport'
  | 'detected_driver_unavailable'
  | 'invalid_decision';

export type ControllerOverrideUpdate =
  | { action: 'keep' }
  | { action: 'clear'; reason: ControllerOverrideInvalidationReason }
  | { action: 'replace' };

export interface ResolvedControllerChoice {
  selection: ExplicitControllerSelection;
  driver: ControllerDriverId;
  source: ControllerChoiceSource;
  detected_identity: PositiveControllerIdentity | null;
  /** Additional restriction only; never promotes an unavailable/internal driver. */
  requires_experimental_mode: boolean;
  mismatch: boolean;
  override_scope: ControllerOverrideScope | null;
  /** Extra check beyond the normal driver handshake required for every connection. */
  requires_experimental_compatibility_handshake: boolean;
}

export type ControllerChoiceOutcome =
  | { outcome: 'resolved'; choice: ResolvedControllerChoice }
  | { outcome: 'selection_required' }
  | {
      outcome: 'mismatch_decision_required';
      selected: ExplicitControllerSelection;
      detected_identity: PositiveControllerIdentity;
      detected_driver: ControllerDriverId | null;
      can_remember_override: boolean;
      invalidated_override_reason: ControllerOverrideInvalidationReason | null;
      allowed_decisions: ControllerMismatchDecision[];
    }
  | { outcome: 'cancelled' }
  | {
      outcome: 'blocked';
      reason: ControllerChoiceBlockReason;
      message: string;
    };

export type ControllerChoiceResolution = ControllerChoiceOutcome & {
  override_update: ControllerOverrideUpdate;
};

export type ControllerConnectionEndpoint =
  | { type: 'serial'; port_name: string; baud_rate: number }
  | { type: 'tcp'; host: string; port: number }
  | { type: 'udp'; host: string; port: number }
  | { type: 'usb'; device_id: string; vendor_id: number; product_id: number };

export interface LihuiyuUsbDeviceInfo {
  bus_id: string;
  device_address: number;
  port_numbers: number[];
  vendor_id: number;
  product_id: number;
  manufacturer: string | null;
  product: string | null;
  serial_number: string | null;
  has_required_bulk_endpoints: boolean | null;
  driver: string | null;
  windows_driver_compatible: boolean | null;
}

/** A JCZ LMC galvo board seen on USB. Listing never opens the board. */
export interface JczUsbDeviceInfo {
  bus_id: string;
  device_address: number;
  port_numbers: number[];
  vendor_id: number;
  product_id: number;
  manufacturer: string | null;
  product: string | null;
  /** The board is waiting for firmware and cannot be used. */
  needs_firmware: boolean;
  driver: string | null;
  windows_driver_compatible: boolean | null;
}

/** Laser sources a JCZ LMC board can drive. */
export type GalvoSourceKind = 'fiber' | 'co2' | 'uv';

/** What the user chose for a galvo connection. The source has no default. */
export interface GalvoConnectionOptions {
  source_kind: GalvoSourceKind | null;
  swap_xy: boolean;
  flip_x: boolean;
  flip_y: boolean;
  correction_file: string | null;
  first_use_acknowledged: boolean;
}

/** One laser source of a galvo machine. Offline placeholders carry only the id and kind. */
export interface GalvoProfileSource {
  id: string;
  kind: 'fiber' | 'diode' | 'co2' | 'uv';
  name?: string;
  max_power_percent?: number;
  frequency_khz_min?: number;
  frequency_khz_max?: number;
  default_frequency_khz?: number;
  /** Pulse widths offered by the profile in ns. Empty disables selection. */
  pulse_widths_ns?: number[];
  /** Fiber source accepts arbitrary integer ns MOPA pulse widths validated against frequency period. */
  adjustable_pulse_width?: boolean;
  pwm_duty_map_percent?: number[];
  fiber_power_map_percent?: number[];
  g3_laser_mode?: number;
  g3_mo_timing?: { open_us: number; close_us: number; leak_type?: number };
  g3_pen_pulses?: { pulse_width_us: number; mopa_width_ns: number };
}

/** New limits for one laser source. Its id, name and kind stay as they are. */
export interface GalvoSourceLimitsInput {
  id: string;
  max_power_percent: number;
  frequency_khz_min: number;
  frequency_khz_max: number;
  default_frequency_khz: number;
  adjustable_pulse_width: boolean;
}

/** JCZ board-level hardware parameters editable in Device Settings. */
export interface JczHardwareParamsInput {
  pointer_port_bit?: number | null;
  open_mo_delay_us?: number | null;
  standby_frequency_khz?: number | null;
  standby_pulse_width_us?: number | null;
  first_pulse_killer_us?: number | null;
  mo_only_when_running: boolean;
}

/** External digital IO trigger and interlock configuration for galvo controllers. */
export interface GalvoIoConfig {
  start_input_bit?: number | null;
  start_active_high: boolean;
  require_full_pulse: boolean;
  stop_input_bit?: number | null;
  stop_active_high: boolean;
  door_input_bit?: number | null;
  door_active_high: boolean;
  done_output_bit?: number | null;
  done_active_high: boolean;
  done_pulse_ms: number;
}

export const DEFAULT_GALVO_IO_CONFIG: GalvoIoConfig = {
  start_input_bit: null,
  start_active_high: false,
  require_full_pulse: false,
  stop_input_bit: null,
  stop_active_high: false,
  door_input_bit: null,
  door_active_high: false,
  done_output_bit: null,
  done_active_high: true,
  done_pulse_ms: 500,
};

/** Live pin transition returned by one-click galvo input detection. */
export interface DetectedGalvoPin {
  bit: number;
  active_high: boolean;
  baseline_mask: number;
  triggered_mask: number;
}

/** Generic motorized Z-axis settings for JCZ and non-G3 BSL galvo profiles. */
export interface GalvoZAxisConfig {
  enabled: boolean;
  steps_per_mm: number;
  reverse: boolean;
  max_travel_mm: number;
}

export const DEFAULT_GALVO_Z_AXIS: GalvoZAxisConfig = {
  enabled: false,
  steps_per_mm: 800,
  reverse: false,
  max_travel_mm: 20,
};

export const BSL_Z_MAX_DOWN_MM = 20;

/** One saved F-Theta lens configuration inside a galvo machine profile. */
export interface GalvoLensSlot {
  id: string;
  name: string;
  focal_length_mm?: number | null;
  field_width_mm: number;
  field_height_mm: number;
  swap_xy: boolean;
  flip_x: boolean;
  flip_y: boolean;
  cor_file_path?: string | null;
  bsl_area_profile?: string | null;
  mirror_distance_mm?: number | null;
  pointer_offset_mm: [number, number];
  pointer_scale_pct: [number, number];
}

/** Galvo settings remembered on a machine profile. */
export interface GalvoProfileSettings {
  pointer_offset_x_mm?: number;
  pointer_offset_y_mm?: number;
  /** Framing pointer X/Y scale percentages around field center (50–150%, default 100%). */
  pointer_scale_x_pct?: number;
  pointer_scale_y_pct?: number;
  /** JCZ framing pointer output port bit (1–15, default 8). */
  pointer_port_bit?: number | null;
  /** JCZ fiber master oscillator opening delay in microseconds (default 8000). */
  open_mo_delay_us?: number | null;
  /** JCZ standby tickle frequency in kHz (default 5 kHz). */
  standby_frequency_khz?: number | null;
  /** JCZ standby tickle pulse width in microseconds (default 2 us). */
  standby_pulse_width_us?: number | null;
  /** JCZ first-pulse-killer timing in microseconds (default 200 us). */
  first_pulse_killer_us?: number | null;
  /** JCZ fiber mode: close master oscillator while paused as well as idle. */
  mo_only_when_running?: boolean;
  cover_input_bit?: number | null;
  cover_alarm_high?: boolean | null;
  /** The owner turned the door check off. Absent means the check is on. */
  cover_check_disabled?: boolean;
  g3_z_axis_index?: number | null;
  g3_lift_half_mm_pulses?: number | null;
  g3_focus_distance?: { mm: number; table_sha256: string } | null;
  g3_source_selector?: { output_bit: number; active_high: boolean } | null;
  field_width_mm: number;
  field_height_mm: number;
  swap_xy: boolean;
  flip_x: boolean;
  flip_y: boolean;
  sources: GalvoProfileSource[];
  /** The machine's mirror and laser timing. */
  timing?: Partial<GalvoTiming>;
  correction_file?: string | null;
  /** This laser's lens settings file on this computer, written by galvo setup. */
  g3_area_profile?: string | null;
  g3_import?: BslImportRecord | null;
  /** The owner said this laser is not a Gweike G3: Experimental. */
  other_bsl_machine?: boolean;
  relative_lift_blocked?: boolean;
  /** Mirrors to the surface in focus, for cylinder correction. Absent uses an estimate. */
  mirror_distance_mm?: number | null;
  /** External digital IO pin configuration (foot pedal, hardware stop, door, done output). */
  io?: GalvoIoConfig | null;
  /** Optional generic motorized Z-axis configuration (JCZ and non-G3 BSL). */
  z_axis?: GalvoZAxisConfig | null;
  /** Saved F-Theta lens slots for 1-click lens switching within one profile. */
  lens_slots?: GalvoLensSlot[];
  /** Identifier of the currently active lens slot in `lens_slots`, if any. */
  active_lens_slot_id?: string | null;
}

export const MIRROR_DISTANCE_MIN_MM = 50;
export const MIRROR_DISTANCE_MAX_MM = 2000;

export type GalvoConfigFormat = 'ezcad_markcfg' | 'seacad_bslcfg';

export interface ImportedGalvoTiming {
  jump_speed_mm_min?: number | null;
  jump_delay_short_us?: number | null;
  jump_delay_long_us?: number | null;
  jump_delay_long_distance_mm?: number | null;
  laser_on_delay_us?: number | null;
  laser_off_delay_us?: number | null;
  mark_end_delay_us?: number | null;
  polygon_delay_us?: number | null;
}

export interface ImportedGalvoConfig {
  field_width_mm: number;
  field_height_mm: number;
  swap_xy?: boolean | null;
  flip_x?: boolean | null;
  flip_y?: boolean | null;
  timing: ImportedGalvoTiming;
  source_kind?: GalvoSourceKind | null;
  mopa_pulse_width_capable?: boolean | null;
  frequency_khz_min?: number | null;
  frequency_khz_max?: number | null;
  default_frequency_khz?: number | null;
  pointer_offset_x_mm?: number | null;
  pointer_offset_y_mm?: number | null;
  referenced_cor_file?: string | null;
}

export interface GalvoConfigImportedField {
  field: string;
  source_key: string;
  display_value: string;
}

export interface GalvoConfigImportReport {
  format: GalvoConfigFormat;
  file_name: string;
  config: ImportedGalvoConfig;
  fields: GalvoConfigImportedField[];
  warnings: string[];
}

/** The mirror distance used when none was entered. Mirrors the Rust estimate. */
export function estimatedMirrorDistanceMm(galvo: Pick<GalvoProfileSettings, 'field_width_mm' | 'field_height_mm'>): number {
  const estimate = 2.4 * Math.max(galvo.field_width_mm, galvo.field_height_mm);
  return Math.min(MIRROR_DISTANCE_MAX_MM, Math.max(MIRROR_DISTANCE_MIN_MM, estimate));
}

/** Where one value of a galvo profile came from during setup. */
export interface BslFieldProvenance {
  field: string;
  file: string;
  key: string;
  units?: string | null;
  kind: 'copied' | 'derived';
}

export interface BslImportRecord {
  schema_version: number;
  imported_at: string;
  provenance: BslFieldProvenance[];
  /** Profile fields setup looked for and did not find. */
  unresolved: string[];
}

/** A folder on this computer that holds one laser's saved settings. */
export interface BslParameterRoot {
  dir: string;
  modified?: string | null;
  sources: string[];
}

/** What galvo setup found on this computer. */
export interface BslSetupCandidates {
  /** A reader for a galvo laser's saved settings exists on this computer. */
  import_supported: boolean;
  /** This computer can read a galvo laser's own settings from the laser over USB. */
  board_read_supported: boolean;
  parameter_roots: BslParameterRoot[];
  /** The galvo board plugged in does not call itself SEA-LASER, as every Gweike G3 board does. */
  other_board?: boolean;
}

/** Which sources of the active laser have a saved focus position. */
export type HeightAction =
  | { kind: 'save_test' | 'reset_test' | 'test_status'; source: string }
  | { kind: 'use_test_row'; source: string; test_id: string; row: number }
  | { kind: 'status' | 'measure' | 'scan' | 'restore' } | { kind: 'save'; draft: string };
export type HeightProgress = { completed: number; total: number };
export type FocusTestStatus = {
  kind: 'test_status';
  height_mm: number | null;
  test: { id: string; step_mm: number } | null;
};
export type HeightResult =
  | FocusTestStatus
  | { kind: 'status'; local: boolean }
  | { kind: 'measured' | 'saved'; height_mm: number }
  | { kind: 'scanned'; draft: string; points: number }
  | { kind: 'restored' };

export interface BslFocusReference {
  local_height?: boolean;
  /** Beam Bench has this laser's height table. */
  height_table: boolean;
  imported_distance_mm?: number;
  /** Present for imported G3 autofocus, even when setup is incomplete. */
  factory_sources?: string[];
  separate_diode_focus?: boolean;
  saved_heights_mm?: Record<string, number>;
  sources: string[];
  confirm_controller?: string;
  controller_mismatch?: boolean;
}

/** One source's lens settings in a draft. Only whether it has a lens map is read here. */
export interface BslAlignment {
  offset_x_mm: number;
  offset_y_mm: number;
  rotation_deg: number;
}

export interface BslAreaSourceDraft {
  scanner_input?: { rotateCenter?: { x: number; y: number } };
  alignment?: BslAlignment;
  profile?: {
    work_area_mm: number; galvo_size_mm: number; rotation_deg: number;
    offset_x_mm: number; offset_y_mm: number; reverse_x: boolean; reverse_y: boolean;
    swap_xy: boolean; grid_sha256: string;
  };
  lens_map?: unknown;
}

/** Everything setup read for one laser, before it is saved. */
export interface BslSetupDraft {
  pen_timing?: GalvoTiming;
  pen_timing_files?: string[];
  use_pen_timing?: boolean;
  schema_version: number;
  galvo: GalvoProfileSettings;
  /** Lens settings per source. Passed back unchanged when saving. */
  area?: { red?: BslAreaSourceDraft | null; blue?: BslAreaSourceDraft | null } | null;
  /** The autofocus height table setup found. Passed back unchanged when saving. */
  height_table?: unknown;
  /** The camera calibration setup found. Passed back unchanged when saving. */
  camera_calibration?: unknown;
  provenance: BslFieldProvenance[];
  unresolved: string[];
  warnings: string[];
  /** What the settings folder held, for a bug report. Passed back unchanged. */
  findings?: string[];
  /** What kind of laser the files that were read describe. Passed back unchanged. */
  shape?: BslSetupShape | null;
  /** What keeps jobs from starting on this laser, said at setup. */
  notices?: BslSetupNotice[];
  /** The catalog facts that matched the files that were read. */
  catalog_facts?: string[];
  /** Stable identifier of the setup record stored for this read. */
  record_id?: string | null;
}

/** Something galvo laser setup says about a laser before its first job. */
export type BslSetupNotice =
  | { kind: 'power_curve_not_plain'; source: string }
  | { kind: 'power_curve_missing'; source: string }
  /** The note by language code; English is always present. */
  | { kind: 'catalog_refused'; note: Record<string, string> };

/** One settings file of a galvo laser with a BSL board, by its names only. */
export interface BslShapeFile {
  name: string;
  laser_type?: number | null;
  groups: string[];
  serializer_info?: string | null;
}

/** What kind of galvo laser a BSL board is in, from the settings files read. */
export interface BslSetupShape {
  board_name?: string | null;
  files: BslShapeFile[];
}

export type ControllerConnectionResult =
  | {
      status: 'connected';
      session_state: SessionState;
      endpoint: ControllerConnectionEndpoint;
      choice: ResolvedControllerChoice;
    }
  | {
      status: 'challenge';
      attempt_id: string;
      endpoint: ControllerConnectionEndpoint;
      detected_identity: PositiveControllerIdentity | null;
      resolution: ControllerChoiceResolution;
    }
  | { status: 'cancelled' };

export type TransportKind = 'serial' | 'tcp' | 'udp' | 'usb_packet';

export interface DeviceIdentity {
  display_name: string;
  manufacturer?: string | null;
  description?: string | null;
  product?: string | null;
  serial_number?: string | null;
  vendor_id?: number | null;
  product_id?: number | null;
  port_name?: string | null;
  host?: string | null;
  tcp_port?: number | null;
  udp_port?: number | null;
  usb_path?: string | null;
}

export interface DeviceCapabilities {
  can_home: boolean;
  can_jog: boolean;
  /** Press-and-hold jogging with a cancel command; false means finite steps only. */
  can_jog_continuous: boolean;
  can_unlock: boolean;
  can_pause_resume: boolean;
  can_set_origin: boolean;
  can_frame: boolean;
  can_run_job: boolean;
  /** The controller reports a trustworthy absolute position. */
  reports_absolute_position: boolean;
  /** Manual laser fire pulses (GCode/GRBL protocol surface only). */
  can_manual_fire: boolean;
  /** Realtime feed/spindle/rapid overrides during a job. */
  can_adjust_overrides: boolean;
  /** Controller supports sending a named job to onboard memory without auto-starting. */
  can_send_to_controller?: boolean;
  /** Controller exposes onboard persistent file storage (list, run, delete, upload). */
  has_controller_storage?: boolean;
  supports_rotary: boolean;
  supports_cylinder: boolean;
  supports_camera_alignment: boolean;
}

export interface RuidaStoredFileInfo {
  index: number;
  name: string;
}

export interface RuidaFileListResult {
  files: RuidaStoredFileInfo[];
  count: number;
  max_files: number;
  directory_id: string;
}

export interface RuidaSendJobResult {
  second_tube_ignored?: boolean;
  file: RuidaStoredFileInfo;
  clear_byte_len: number;
  layers: number;
}

export interface RuidaDeleteFilesResult {
  deleted_indices: number[];
  files: RuidaStoredFileInfo[];
  count: number;
  max_files: number;
  directory_id: string;
}

export interface RuidaUploadRdResult {
  file: RuidaStoredFileInfo;
  clear_byte_len: number;
}

export interface MachineRuntimeState {
  controller_family: ControllerFamily | null;
  controller_model: ControllerModel | null;
  controller_driver: ControllerDriverId | null;
  controller_selection: ExplicitControllerSelection | null;
  experimental_mode: boolean;
  product_tier: ControllerProductTier | null;
  evidence_state: ControllerEvidenceState | null;
  transport_kind: TransportKind | null;
  capabilities: DeviceCapabilities | null;
  session_state: SessionState;
  controller_settings?: Record<string, string> | null;
}

export interface DiscoveryCandidate {
  id: string;
  controller_family: ControllerFamily;
  controller_model: ControllerModel;
  transport_kind: TransportKind;
  identity: DeviceIdentity;
  confidence: number;
  capabilities: DeviceCapabilities;
  /** `null` means legacy availability has not been normalized yet. */
  product_tier: ControllerProductTier | null;
  /** `null` means legacy evidence has not been normalized yet. */
  evidence_state: ControllerEvidenceState | null;
  status_text: string;
  unsupported_reason?: string | null;
}

export type DiscoveryPhase = 'idle' | 'scanning' | 'completed' | 'cancelled';

export interface DiscoveryTcpTarget {
  host: string;
  port: number;
  label?: string | null;
}

export interface DiscoveryUsbTarget {
  device_path: string;
  manufacturer?: string | null;
  product?: string | null;
}

export interface DiscoveryScanState {
  phase: DiscoveryPhase;
  status_text: string;
  candidates: DiscoveryCandidate[];
  scanned_serial_count: number;
  scanned_tcp_count: number;
  scanned_usb_count: number;
  started_at?: string | null;
  completed_at?: string | null;
}

export type PreflightOutcome = 'pass' | 'pass_with_warnings' | 'fail';
/** `contour` traces the artwork's real edges and is for galvo lasers only. */
export type FrameMode = 'rectangular' | 'rubber_band' | 'contour';
export type OverrideAction = 'reset' | 'increase_10' | 'decrease_10' | 'increase_1' | 'decrease_1';

export interface PreflightCheck {
  category: string;
  description: string;
  passed: boolean;
  /** English summary; `detail` carries the values for localized display. */
  message: string;
  detail?: PreflightDetail;
}

/** Values behind a preflight check message. Lengths are in millimetres. */
export type PreflightDetail =
  | { kind: 'session_state'; state: string }
  | { kind: 'machine_state'; state: string }
  | { kind: 'segment_count'; count: number }
  | {
      kind: 'plan_bounds';
      min_x: number;
      min_y: number;
      max_x: number;
      max_y: number;
      bed_width: number;
      bed_height: number;
    }
  | { kind: 'raster_motion'; axis: string; lo: number; hi: number; limit: number; margin: number };

export interface PreflightAdvisory {
  code: string;
  description: string;
  message: string;
  recommended_overscan_mm?: number | null;
  recommended_speed_mm_min?: number | null;
}

export interface PreflightReport {
  outcome: PreflightOutcome;
  checks: PreflightCheck[];
  advisories?: PreflightAdvisory[];
}

/** Optical source kind on a multi-source G-code laser machine. */
export type GcodeSourceKind = 'diode' | 'infrared';

/** One selectable laser source on a multi-source G-code machine profile. */
export interface GcodeLaserSource {
  id: string;
  name: string;
  wavelength_nm: number;
  kind: GcodeSourceKind;
  select_gcode: string;
  visible_for_framing: boolean;
  power_scale_max?: number | null;
}

export type CustomGcodeBaseFlavor = 'grbl' | 'marlin' | 'smoothieware';

/** Safe template-based G-code dialect configuration for uncommon G-code controllers. */
export interface CustomGcodeDialect {
  enabled: boolean;
  base_flavor: CustomGcodeBaseFlavor;
  job_header: string;
  job_footer: string;
  laser_on: string;
  laser_off: string;
  rapid_move: string;
  linear_move: string;
  dwell: string;
  air_on: string;
  air_off: string;
  allow_live_streaming: boolean;
}

export interface CustomGcodePreview {
  valid: boolean;
  lines: string[];
  errors: string[];
}

export interface ScanningOffsetEntry {
  speed_mm_min: number;
  offset_mm: number;
}

export type MachineConnectionPreference =
  | {
      type: 'serial';
      port_name: string;
      baud_rate: number;
      controller_selection: ControllerSelection;
    }
  | {
      type: 'network';
      host: string;
      port: number;
      controller_selection: ControllerSelection;
    };

export type SerialDtrMode = 'auto' | 'assert' | 'off';
export type GrblJogMode = 'auto' | 'realtime_j' | 'g91_fallback';

/** Match the maximum axis travel accepted by the onboarding service. */
export const BED_DIMENSION_MAX_MM = 3000;

export type ZAxisMode = 'relative_temporary' | 'absolute_work_coord';

export type RotaryAxis = 'x' | 'y' | 'z' | 'a';
export type RuidaRotaryAxis = 'y' | 'u';

/**
 * Documented Ruida wire-protocol swizzle magic keys (most common first).
 * Mirrors `beambench_core::RUIDA_KNOWN_MAGIC_KEYS` and `beambench_ruida::KNOWN_RUIDA_MAGIC_KEYS`.
 */
export const RUIDA_MAGIC_KEYS = [
  0x88, 0x11, 0x10, 0x13, 0x16, 0x1a, 0x33, 0x34, 0x38, 0x60, 0x75, 0x76, 0x77, 0x83, 0x99, 0xa1,
] as const;

export type RuidaMagicKey = (typeof RUIDA_MAGIC_KEYS)[number];

export interface RuidaRotaryApplyInput {
  enabled?: boolean;
  axis?: RuidaRotaryAxis;
  rotary_type?: 'roller' | 'chuck';
  steps_per_rotation?: number;
  roller_diameter_mm?: number;
  object_diameter_mm?: number;
}

export interface RuidaRotaryApplyResult {
  verified: boolean;
  enabled: boolean;
  axis: RuidaRotaryAxis;
  steps_per_rotation: number;
  diameter_mm: number;
  system_settings_raw: number;
  u_axis_control_raw: number | null;
  requires_power_cycle: boolean;
  requires_esc_homing_skip: boolean;
}

export interface RuidaRotaryTestTurnInput {
  steps_per_rotation?: number;
  axis?: RuidaRotaryAxis;
  rotary_type?: 'roller' | 'chuck';
  roller_diameter_mm?: number;
  object_diameter_mm?: number;
  reverse_direction?: boolean;
}

export interface RuidaRotaryTestTurnResult {
  axis: RuidaRotaryAxis;
  diameter_mm: number;
  circumference_mm: number;
  reverse_direction: boolean;
  speed_mm_min: number;
}

export interface MachineProfile {
  speed_time_unit?: 'seconds' | 'minutes' | null;
  id: string;
  name: string;
  preset_id?: string | null;
  preset_version?: number | null;
  bed_width_mm: number;
  bed_height_mm: number;
  max_speed_mm_min: number;
  acceleration_mm_s2?: number;
  grbl_use_controller_bed?: boolean;
  exhaust_direction?: 'front' | 'rear' | 'left' | 'right' | null;
  junction_deviation_mm?: number;
  max_power_percent: number;
  s_value_max: number;
  homing_enabled: boolean;
  home_on_connect?: boolean;
  default_baud_rate: number;
  firmware_type: string;
  notes: string;
  /** Last successful local endpoint. Omitted by portable profile exports. */
  connection_preference?: MachineConnectionPreference | null;
  /** Set once a galvo board has been connected with this profile. */
  galvo?: GalvoProfileSettings | null;
  origin: 'top_left' | 'top_right' | 'bottom_left';
  laser_offset_x: number;
  laser_offset_y: number;
  enable_laser_offset: boolean;
  swap_xy: boolean;
  selected_camera_id: string | null;
  selected_camera_name?: string | null;
  network_camera_url?: string | null;
  camera_calibration: CameraCalibration | null;
  camera_alignment: CameraAlignment | null;
  camera_configs?: Record<string, CameraProfileConfig>;
  job_checklist: boolean;
  frame_continuously: boolean;
  laser_on_when_framing: boolean;
  tab_pulse_width_ms: number;
  cnc_machine: boolean;
  use_constant_power: boolean;
  emit_s_every_g1: boolean;
  grbl_raster_clustering?: boolean;
  use_g0_for_overscan: boolean;
  air_assist_on_gcode?: string;
  air_assist_off_gcode?: string;
  air_assist_on_delay_ms?: number;
  job_header_gcode?: string;
  job_footer_gcode?: string;
  transfer_mode?: 'buffered' | 'synchronous';
  /** DTR signal policy when opening a serial port. */
  serial_dtr_mode?: SerialDtrMode;
  /** GRBL manual jogging command mode (`$J=` vs finite `G91 G0`/`G90` fallback). */
  grbl_jog_mode?: GrblJogMode;
  preferred_default_origin?: 'top_left' | 'top_right' | 'bottom_left' | null;
  scanning_offsets: ScanningOffsetEntry[];
  enable_scanning_offset: boolean;
  dot_width_mm: number;
  enable_dot_width: boolean;
  /** M3: whether the machine supports Z-axis motions (gates Focus Test live actions). */
  supports_z_moves?: boolean;
  /** Controlled Z move feed rate for GRBL Z offsets and Focus Test sweeps. */
  z_move_feed_mm_min?: number;
  /** How Z-axis offsets and per-pass focus steps are interpreted during jobs. */
  z_mode?: ZAxisMode;
  /** Invert Z movement direction for rising-bed vs. lowering-head machines. */
  z_reverse_direction?: boolean;
  /** Stay at the current Z height across consecutive cut entries instead of retracting between entries. */
  optimize_z_moves?: boolean;
  /** Ruida controller channel used for finite manual lift-table jogging. */
  ruida_table_axis?: 'disabled' | 'z' | 'u';
  /** Optional Ruida wire-protocol swizzle key (`null`/`undefined` = standard `0x88`). */
  ruida_magic_key?: number | null;
  /** Two laser tubes on one Ruida controller, chosen per cut entry. */
  ruida_two_tubes?: boolean;
  ruida_head2_offset_x_mm?: number;
  ruida_head2_offset_y_mm?: number;
  /** Ruida controller axis channel wired to a rotary attachment (`y` or `u`). */
  ruida_rotary_axis?: RuidaRotaryAxis;
  /** Stepper pulses per full 360° revolution for a Ruida rotary attachment. */
  ruida_rotary_steps_per_rotation?: number;
  marlin_laser_command_mode?: 'standard' | 'fan_pwm';
  /** Manual fire button is hidden unless this is explicitly enabled. */
  enable_laser_fire_button?: boolean;
  /** Manual fire power in 0-100 percent units. 1 means 1%. */
  default_fire_power_percent?: number;
  /** M3: persisted Material/Focus/Interval Test dialog state. */
  quality_test_settings?: QualityTestSettings;
  /** Map G-code output to a configured rotary attachment. */
  rotary_enabled?: boolean;
  rotary_type?: 'roller' | 'chuck';
  rotary_axis?: RotaryAxis;
  /** Controller-coordinate millimetres that rotate the attachment once. */
  rotary_mm_per_rotation?: number;
  rotary_roller_diameter_mm?: number;
  rotary_object_diameter_mm?: number;
  rotary_reverse_direction?: boolean;
  /** Motor steps per full rotation of a galvo rotary attachment. */
  galvo_rotary_steps_per_rotation?: number | null;
  /** Strip width in millimetres for split-by-width galvo rotary marking. */
  galvo_rotary_strip_width_mm?: number | null;
  /** When true, the galvo rotary object lies front-to-back (slicing across X). */
  galvo_rotary_front_to_back?: boolean | null;
  /** Symmetric overlap in millimetres between adjacent galvo rotary strips (0.0..=2.0). */
  galvo_rotary_overlap_mm?: number;
  /** Keep discrete vector shapes within max_shape_size_mm intact in a single strip. */
  galvo_rotary_run_whole_shapes?: boolean;
  /** Max shape span along rotary axis (mm) kept whole when run_whole_shapes is enabled. */
  galvo_rotary_max_shape_size_mm?: number;
  /** Selected xTool V2 machine family key (e.g. "f2_ultra", "p3", "x1"). */
  xtool_v2_model?: string | null;
  /** Last measured xTool V2 focus V/Z reference in millimetres. */
  xtool_v2_focus_v_mm?: number | null;
  /** Selectable laser sources on a multi-source G-code machine (absent/empty on single-source machines). */
  gcode_sources?: GcodeLaserSource[];
  /** Optional custom G-code template dialect (Safe Template Mode). */
  custom_gcode_dialect?: CustomGcodeDialect | null;
}

export interface XToolV2MeasureResult {
  material_height_mm: number;
  sensor_distance_mm?: number | null;
  focus_axis_mm?: number | null;
  bed_focus_reference_mm?: number | null;
}

export interface MachineProfilePreset {
  id: string;
  version: number;
  name: string;
  description: string;
  guidance_key?: string;
  advisory_text: string | null;
  firmware_type: string;
  default_baud_rate: number;
  bed_width_mm: number;
  bed_height_mm: number;
  max_speed_mm_min: number;
  max_power_percent: number;
  s_value_max: number;
  homing_enabled: boolean;
  origin: 'top_left' | 'top_right' | 'bottom_left';
  use_constant_power: boolean;
  emit_s_every_g1: boolean;
  use_g0_for_overscan: boolean;
  air_assist_on_gcode: string;
  air_assist_off_gcode: string;
  air_assist_on_delay_ms: number;
  job_header_gcode: string;
  job_footer_gcode: string;
  transfer_mode: 'buffered' | 'synchronous';
  preferred_default_origin: 'top_left' | 'top_right' | 'bottom_left' | null;
  source_capabilities?: {
    source_kind: string;
    frequency_min_khz?: number | null;
    frequency_max_khz?: number | null;
  } | null;
  /** Selectable laser sources on unified multi-source G-code presets. */
  gcode_sources?: GcodeLaserSource[];
}

export interface ProfileFieldDiff {
  field: string;
  old: unknown;
  new: unknown;
}

export interface ApplyPresetResult {
  applied: boolean;
  profile: MachineProfile;
  diff: ProfileFieldDiff[];
}

export interface PresetSuggestion {
  suggestion: string | null;
  reason: 'matched' | 'no_match' | 'not_connected' | 'unknown_firmware';
}

// ---------------------------------------------------------------------------
// M3 — Quality Test types (mirrors beambench-core::quality_test)
// ---------------------------------------------------------------------------

export type FocusTestZMode = 'AbsoluteWorkCoord' | 'RelativeTemporary';
export type MaterialTestAxisParam =
  | 'speed'
  | 'power'
  | 'interval'
  | 'passes'
  /** Galvo sources only: pulse frequency in kHz. */
  | 'frequency'
  /** Galvo sources with a choice of pulse widths only, in nanoseconds. */
  | 'pulse_width';

export interface MaterialTestAxis {
  param: MaterialTestAxisParam;
  count: number;
  min: number;
  max: number;
}

export interface MaterialTestSettings {
  label_units?: ['mm' | 'inches', 'seconds' | 'minutes'];
  x_axis: MaterialTestAxis;
  y_axis: MaterialTestAxis;
  cell_w_mm: number;
  cell_h_mm: number;
  cell_spacing_mm: number;
  sample_entry: CutEntry;
  text_entry: CutEntry;
  border_entry: CutEntry;
  enable_text: boolean;
  enable_border: boolean;
  absolute_center_enabled: boolean;
  x_center_mm: number;
  y_center_mm: number;
}

export interface MaterialTestRecipe {
  id: string;
  name: string;
  settings: MaterialTestSettings;
}

export interface FocusTestSettings {
  z_min_mm: number;
  z_max_mm: number;
  speed_mm_min: number;
  power_percent: number;
  intervals: number;
  mode: FocusTestZMode;
  line_length_mm: number;
  step_spacing_mm: number;
  perforated_labels: boolean;
}

export interface IntervalTestSettings {
  interval_min_mm: number;
  interval_max_mm: number;
  speed_mm_min: number;
  power_percent: number;
  steps: number;
  cell_w_mm: number;
  cell_h_mm: number;
  cell_spacing_mm: number;
  /** Source, frequency and pulse width for a galvo laser. */
  galvo?: GalvoEntrySettings | null;
}

export interface QualityTestSettings {
  material: MaterialTestSettings;
  focus: FocusTestSettings;
  interval: IntervalTestSettings;
  material_recipes: MaterialTestRecipe[];
  active_material_recipe_id: string | null;
}

export type QualityTestRequest =
  | { kind: 'g3_focus'; [k: string]: unknown; profile_id: string; step_mm: number; speed_mm_min: number; power_percent: number; galvo: GalvoEntrySettings }
  | ({ kind: 'material'; [k: string]: unknown } & MaterialTestSettings)
  | ({ kind: 'focus'; [k: string]: unknown } & FocusTestSettings)
  | ({ kind: 'interval'; [k: string]: unknown } & IntervalTestSettings);

export type QualityTestWarning =
  | {
      kind: 'bounds_exceeded';
      bbox_w_mm: number;
      bbox_h_mm: number;
      bed_w_mm: number;
      bed_h_mm: number;
    }
  | { kind: 'font_fallback'; requested_family: string };

export type QualityTestError =
  | {
      kind: 'bounds_exceeded';
      bbox_w_mm: number;
      bbox_h_mm: number;
      bed_w_mm: number;
      bed_h_mm: number;
    }
  | { kind: 'z_support_required' }
  | { kind: 'material_height_required' }
  | { kind: 'unsupported_z_backend' }
  | { kind: 'no_active_machine_profile' }
  | { kind: 'job_in_progress' }
  | { kind: 'current_position_unavailable' }
  | { kind: 'user_origin_not_set' }
  /** The machine's own checks refused the test. The message is shown as it is. */
  | { kind: 'refused'; message: string }
  | { kind: 'internal'; message?: string; value?: string; 0?: string };

const DEFAULT_SAMPLE_ENTRY: CutEntry = {
  id: '00000000-0000-0000-0000-000000000001',
  operation: 'fill',
  speed_mm_min: 1000,
  power_percent: 50,
  raster_settings: defaultRasterSettings(),
  vector_settings: null,
  air_assist: false,
  power_min_percent: 0,
  z_offset_mm: 0,
  gcode_prefix: '',
  gcode_suffix: '',
  output_enabled: true,
};

const DEFAULT_TEXT_ENTRY: CutEntry = {
  id: '00000000-0000-0000-0000-000000000002',
  operation: 'line',
  speed_mm_min: 1000,
  power_percent: 25,
  raster_settings: null,
  vector_settings: defaultVectorSettings(),
  air_assist: false,
  power_min_percent: 0,
  z_offset_mm: 0,
  gcode_prefix: '',
  gcode_suffix: '',
  output_enabled: true,
};

const DEFAULT_BORDER_ENTRY: CutEntry = {
  ...DEFAULT_TEXT_ENTRY,
  id: '00000000-0000-0000-0000-000000000003',
  power_percent: 50,
};

export const DEFAULT_MATERIAL_TEST_SETTINGS: MaterialTestSettings = {
  x_axis: { param: 'power', count: 5, min: 10, max: 100 },
  y_axis: { param: 'speed', count: 5, min: 300, max: 3000 },
  cell_w_mm: 10,
  cell_h_mm: 10,
  cell_spacing_mm: 4,
  sample_entry: DEFAULT_SAMPLE_ENTRY,
  text_entry: DEFAULT_TEXT_ENTRY,
  border_entry: DEFAULT_BORDER_ENTRY,
  enable_text: true,
  enable_border: true,
  absolute_center_enabled: false,
  x_center_mm: 0,
  y_center_mm: 0,
};

export const DEFAULT_FOCUS_TEST_SETTINGS: FocusTestSettings = {
  z_min_mm: -2,
  z_max_mm: 2,
  speed_mm_min: 1000,
  power_percent: 50,
  intervals: 9,
  mode: 'AbsoluteWorkCoord',
  line_length_mm: 30,
  step_spacing_mm: 5,
  perforated_labels: false,
};

export const DEFAULT_INTERVAL_TEST_SETTINGS: IntervalTestSettings = {
  interval_min_mm: 0.05,
  interval_max_mm: 0.3,
  speed_mm_min: 1000,
  power_percent: 50,
  steps: 6,
  cell_w_mm: 15,
  cell_h_mm: 15,
  cell_spacing_mm: 4,
};

export const DEFAULT_QUALITY_TEST_SETTINGS: QualityTestSettings = {
  material: DEFAULT_MATERIAL_TEST_SETTINGS,
  focus: DEFAULT_FOCUS_TEST_SETTINGS,
  interval: DEFAULT_INTERVAL_TEST_SETTINGS,
  material_recipes: [],
  active_material_recipe_id: null,
};

export type DeviceFileFormat = 'lbdev' | 'lbzip' | 'lbvendor';

export type ImportedControllerFamily =
  | 'grbl'
  | 'marlin'
  | 'smoothieware'
  | 'ruida'
  | 'bsl'
  | 'jcz'
  | 'unsupported';

export type ImportedControllerSupport = 'supported' | 'experimental' | 'unsupported';

export interface DeviceFileVendorMetadata {
  vendor_name?: string | null;
  vendor_url?: string | null;
  support_url?: string | null;
}

export interface ImportedDeviceReview {
  explicit_geometry?: boolean;
  source_baud?: number | null;
  source_s_scale?: number | null;
  source_auto_home?: boolean | null;
  source_file: string;
  display_name: string;
  source_controller: string;
  controller_family: ImportedControllerFamily;
  firmware_type: string;
  support_status: ImportedControllerSupport;
  importable: boolean;
  found: string[];
  warnings: string[];
  redacted_macro_count: number;
  profile?: MachineProfile | null;
}

export interface DeviceFileImportReport {
  format: DeviceFileFormat;
  vendor?: DeviceFileVendorMetadata | null;
  devices: ImportedDeviceReview[];
  warnings: string[];
}

export type RuidaSettingGroup = 'user' | 'vendor';
export type RuidaSettingValueKind = 'number' | 'return_position' | 'axis_control_bitmask';
export type RuidaCalibrationAxis = 'X' | 'Y';

export interface RuidaSettingValue {
  address: number;
  id: string;
  key: string;
  group: RuidaSettingGroup;
  value_kind: RuidaSettingValueKind;
  raw_value: number;
  display_value: number;
  scale: number;
  unit?: string | null;
  min_display: number;
  max_display: number;
  raw_min: number;
  raw_max: number;
  calibratable_axis?: RuidaCalibrationAxis | null;
  source: string;
}

export interface RuidaSettingWriteItem {
  address: number;
  raw_value: number;
}

export interface RuidaSettingsWriteResult {
  written: RuidaSettingValue[];
  total_written: number;
}
