import { Channel } from '@tauri-apps/api/core';
import type { HeightAction, HeightProgress, HeightResult } from '../types/machine';
import { invoke } from './invoke';
import { open, save } from '@tauri-apps/plugin-dialog';
import i18n from '../i18n';
import type {
  PortInfo,
  SessionState,
  MachineStatus,
  MachineRuntimeState,
  PreflightReport,
  JobProgress,
  MachineProfile,
  CustomGcodeDialect,
  CustomGcodePreview,
  MachineProfilePreset,
  ProfileFieldDiff,
  ApplyPresetResult,
  PresetSuggestion,
  FrameMode,
  OverrideAction,
  ControllerConnectionResult,
  ControllerMismatchDecision,
  ControllerSelection,
  LihuiyuUsbDeviceInfo,
  JczUsbDeviceInfo,
  GalvoConnectionOptions,
  GalvoLensSlot,
  GalvoSourceLimitsInput,
  JczHardwareParamsInput,
  BslSetupCandidates,
  BslFocusReference,
  BslSetupDraft,
  DeviceFileImportReport,
  GalvoConfigImportReport,
  ImportedGalvoConfig,
  RuidaRotaryApplyInput,
  RuidaRotaryApplyResult,
  RuidaRotaryTestTurnInput,
  RuidaRotaryTestTurnResult,
  XToolV2MeasureResult,
  RuidaFileListResult,
  RuidaSendJobResult,
  RuidaDeleteFilesResult,
  RuidaUploadRdResult,
  RuidaSettingValue,
  RuidaSettingWriteItem,
  RuidaSettingsWriteResult,
} from '../types/machine';
import type { SessionJobOptions } from '../types/jobOptions';
import type { ConsoleEntry } from '../types/console';
import type { SavedPosition } from '../types/commands';
import type { CameraAlignment, CameraFrameHandle } from '../types/camera';

export type GalvoCrosshairTarget = 'field_center' | 'job_center';

export interface LaserFireStartResult {
  token: string;
  power_percent: number;
  s_value: number;
  keepalive_interval_ms: number;
  max_duration_ms: number;
}

export interface BslFocusSetting {
  z_offset_mm: number;
  material_height_mm?: number;
}

interface BslFrameRehearsal {
  width_mm: number;
  height_mm: number;
  outline_center_mm: { x: number; y: number };
  speed_mm_min: number;
  jumps_from_center_mm: { x: number; y: number }[];
  mirror_move_count: number;
  /** A laser with one source has one of the two. */
  calibration?: { red?: { work_area_mm: number }; blue?: { work_area_mm: number } };
}

const MAX_GRBL_SETTING_ID = 0xffff;
const MACHINE_PROFILE_EXTENSION = 'bbprofile';
const DEVICE_FILE_EXTENSIONS = ['lbdev', 'lbzip', 'lbvendor'];

function machineProfileDefaultPath(profileName: string): string {
  const safeName = profileName
    .trim()
    .replace(/[<>:"/\\|?*]/g, '_')
    .replace(/[. ]+$/g, '');
  return `${safeName || 'machine-profile'}.${MACHINE_PROFILE_EXTENSION}`;
}

function ensureMachineProfileExtension(path: string): string {
  return path.toLowerCase().endsWith(`.${MACHINE_PROFILE_EXTENSION}`)
    ? path
    : `${path}.${MACHINE_PROFILE_EXTENSION}`;
}

function validateGrblSettingWrite(key: number, value: number): void {
  if (!Number.isInteger(key) || key < 0 || key > MAX_GRBL_SETTING_ID) {
    throw new RangeError(`GRBL setting ID must be an integer from 0 to ${MAX_GRBL_SETTING_ID}`);
  }
  if (!Number.isFinite(value)) {
    throw new RangeError('GRBL setting value must be a finite number');
  }
}

type BslAxisReading = {
      status_word: number;
      configured_z_axis?: number;
      axes: { position_word: number; pulses_from_sdk_default: number; stopped: boolean;
        zero_signal: boolean; negative_limit_signal: boolean; positive_limit_signal: boolean }[];
    };

export const machineService = {
  async listSerialPorts(): Promise<PortInfo[]> {
    return invoke<PortInfo[]>('list_serial_ports');
  },

  async connect(portName: string, baudRate?: number): Promise<SessionState> {
    return invoke<SessionState>('connect_machine', { portName, baudRate });
  },

  async beginControllerConnection(
    portName: string,
    baudRate: number | undefined,
    selection: ControllerSelection,
  ): Promise<ControllerConnectionResult> {
    return invoke<ControllerConnectionResult>('begin_controller_connection', {
      portName,
      baudRate,
      selection,
    });
  },

  /** Connect at exactly this port and speed, skipping all detection. */
  async connectSerialManually(
    portName: string,
    baudRate: number,
    controller: 'grbl',
    confirmedSValueMax: number,
  ): Promise<ControllerConnectionResult> {
    return invoke<ControllerConnectionResult>('connect_serial_manually', {
      portName,
      baudRate,
      controller,
      confirmedSValueMax,
    });
  },

  async beginNetworkControllerConnection(
    host: string,
    port: number,
    selection: ControllerSelection,
  ): Promise<ControllerConnectionResult> {
    return invoke<ControllerConnectionResult>('begin_network_controller_connection', {
      host,
      port,
      selection,
    });
  },

  async pairXToolV2(host: string, port: number): Promise<ControllerConnectionResult> {
    return invoke<ControllerConnectionResult>('pair_xtool_v2', { host, port });
  },

  async xtoolV2Measure(xMm?: number, yMm?: number): Promise<XToolV2MeasureResult> {
    return invoke<XToolV2MeasureResult>('xtool_v2_measure', { xMm, yMm });
  },

  async captureXToolV2Camera(cameraKind?: string): Promise<CameraFrameHandle> {
    return invoke<CameraFrameHandle>('capture_xtool_v2_camera', { cameraKind });
  },

  async captureAliencellCamera(): Promise<CameraFrameHandle> {
    return invoke<CameraFrameHandle>('capture_aliencell_camera');
  },

  async listLihuiyuUsbDevices(): Promise<LihuiyuUsbDeviceInfo[]> {
    return invoke<LihuiyuUsbDeviceInfo[]>('list_lihuiyu_usb_devices');
  },

  async listJczUsbDevices(): Promise<JczUsbDeviceInfo[]> {
    return invoke<JczUsbDeviceInfo[]>('list_jcz_usb_devices');
  },

  async setGalvoPointer(
    profileId: string,
    offset: [number, number],
    scalePct?: [number, number] | null,
  ): Promise<MachineProfile> {
    return invoke<MachineProfile>('set_galvo_pointer', { profileId, offset, scalePct: scalePct ?? null });
  },

  async setBslPointer(profileId: string, offset: [number, number]): Promise<MachineProfile> {
    return invoke<MachineProfile>('set_bsl_pointer', { profileId, offset });
  },

  async bslHeightPoints(profileId: string): Promise<[number, number, number][]> {
    return invoke<[number, number, number][]>('bsl_height_points', { profileId });
  },

  async setGalvoTiming(profileId: string, timing: import('../types/project').GalvoTiming): Promise<MachineProfile> {
    return invoke<MachineProfile>('set_galvo_timing', { profileId, timing });
  },

  async setBslTiming(profileId: string, timing: import('../types/project').GalvoTiming): Promise<MachineProfile> {
    return invoke<MachineProfile>('set_bsl_timing', { profileId, timing });
  },

  async setJczHardwareParams(
    profileId: string,
    params: JczHardwareParamsInput,
  ): Promise<MachineProfile> {
    return invoke<MachineProfile>('set_jcz_hardware_params', { profileId, params });
  },

  async saveGalvoLensSlot(profileId: string, slot: GalvoLensSlot): Promise<MachineProfile> {
    return invoke<MachineProfile>('save_galvo_lens_slot', { profileId, slot });
  },

  async selectGalvoLensSlot(profileId: string, slotId: string): Promise<MachineProfile> {
    return invoke<MachineProfile>('select_galvo_lens_slot', { profileId, slotId });
  },

  async deleteGalvoLensSlot(profileId: string, slotId: string): Promise<MachineProfile> {
    return invoke<MachineProfile>('delete_galvo_lens_slot', { profileId, slotId });
  },

  async setGalvoSourceLimits(
    profileId: string,
    sources: GalvoSourceLimitsInput[],
  ): Promise<MachineProfile> {
    return invoke<MachineProfile>('set_galvo_source_limits', { profileId, sources });
  },

  async setBslDoorCheck(profileId: string, enabled: boolean): Promise<MachineProfile> {
    return invoke<MachineProfile>('set_bsl_door_check', { profileId, enabled });
  },

  async setGalvoIoConfig(
    profileId: string,
    io: import('../types/machine').GalvoIoConfig,
  ): Promise<MachineProfile> {
    return invoke<MachineProfile>('set_galvo_io_config', { profileId, io });
  },

  async detectGalvoInputPin(timeoutMs?: number): Promise<import('../types/machine').DetectedGalvoPin> {
    return invoke<import('../types/machine').DetectedGalvoPin>('detect_galvo_input_pin', {
      timeoutMs,
    });
  },

  async setGalvoFootPedalArmed(armed: boolean): Promise<boolean> {
    return invoke<boolean>('set_galvo_foot_pedal_armed', { armed });
  },

  /** Look for a galvo laser's saved settings on this computer. */
  async discoverBslSetup(): Promise<BslSetupCandidates> {
    return invoke<BslSetupCandidates>('discover_bsl_setup');
  },

  /** Read one laser's saved settings into a draft. Nothing is saved. */
  async inspectBslImport(parameterRoot: string, recordId?: string): Promise<BslSetupDraft> {
    return invoke<BslSetupDraft>(
      'inspect_bsl_import',
      recordId
        ? { selection: { parameter_root: parameterRoot }, recordId }
        : { selection: { parameter_root: parameterRoot } },
    );
  },

  /** Read the connected laser's own settings from the laser into a draft. Nothing is saved. */
  async backupBslBoard(usbPath?: string): Promise<string | null> {
    return invoke<string | null>('backup_bsl_board', { usbPath });
  },

  async readBslFromBoard(usbPath?: string, recordId?: string): Promise<BslSetupDraft> {
    return invoke<BslSetupDraft>(
      'read_bsl_from_board',
      recordId ? { usbPath, recordId } : { usbPath },
    );
  },

  /**
   * Save a reviewed draft as a new, active galvo machine. `otherMachine` says the
   * laser is not a Gweike G3 but another laser with the same board.
   */
  async applyBslImport(draft: BslSetupDraft, name: string, otherMachine = false): Promise<MachineProfile> {
    return invoke<MachineProfile>('apply_bsl_import', { draft, name, otherMachine });
  },

  /** Add a named galvo laser with standard values and make it the active machine. */
  async addBasicBsl(name: string, otherMachine = false): Promise<MachineProfile> {
    return invoke<MachineProfile>('add_basic_bsl', { name, otherMachine });
  },

  async pickFolder(title: string): Promise<string | null> {
    const selected = await open({ title, multiple: false, directory: true });
    return typeof selected === 'string' ? selected : null;
  },

  async readTopwisdomUsb() {
    return invoke<{ width_mm: number; height_mm: number; x_mm: number; y_mm: number }>('read_topwisdom_usb');
  },

  async inspectBslUsb(): Promise<string[]> {
    return invoke<string[]>('inspect_bsl_usb');
  },

  /** True where a status read can work: everywhere, directly over USB. */
  async bslStatusAvailable(): Promise<boolean> {
    return invoke<boolean>('bsl_status_available');
  },

  async bslWorkLightConfigured(): Promise<boolean> {
    return invoke<boolean>('bsl_work_light_configured');
  },

  async setBslWorkLight(level: 'on' | 'off' | `level${number}`): Promise<void> {
    return invoke<void>('set_bsl_work_light', { level });
  },

  /** Linux: let this user open laser controllers over USB. Asks for the password. */
  async allowUsbAccess(): Promise<void> {
    return invoke<void>('allow_usb_access');
  },

  async checkBslStop() {
    return invoke<
      | { outcome: 'finished'; job: { finished_ms: number } }
      | { outcome: 'stopped'; first_busy_ms: number | null; elapsed_ms: number; stop_to_idle_ms?: number }
    >('check_bsl_stop');
  },

  async readE3Status(candidateId: string) {
    return invoke<{ activity: number; flag: number; buffer_word: number }>('read_e3_status', { candidateId });
  },

  async previewE3Timing(khz: number, widthUs: number, deltaMm: number) {
    return invoke<[{ period_ticks: number; high_ticks: number }, number]>(
      'preview_e3_timing', { khz, widthUs, deltaMm },
    );
  },

  async inspectE3Lens(bytes: number[], fieldMm: number) {
    return invoke<{ field_mm: number; grids: number[]; deviations: Array<{
      rms_mm: number; peak_mm: number; peak_xy_mm: number[]; peak_delta_mm: number[]; tiles_mm: number[];
    }> }>('inspect_e3_lens', { bytes, fieldMm });
  },

  async readBslBoardStatus() {
    return invoke<{
      connected: boolean;
      cache_ready: boolean;
      free_4k_blocks: number;
      list_state: 'idle' | 'open' | 'looping' | 'running' | 'paused' | null;
    }>('read_bsl_board_status');
  },

  async observeBslCover(position: 'closed' | 'open' | 'reclosed', inputBit: number, comparisonId: string | null) {
    return invoke<{ comparison_id: string; input_mask: number; previous_mask: number | null }>(
      'observe_bsl_cover', { position, inputBit, comparisonId },
    );
  },

  async readBslInputs() {
    return invoke<{ input_mask: number; previous_mask: number | null }>('read_bsl_inputs');
  },

  async readBslAxes() {
    return invoke<BslAxisReading>('read_bsl_axes');
  },

  async stepBslLift(up: boolean, distanceMm: number) {
    return invoke<BslAxisReading>('step_bsl_lift', { up, distanceMm });
  },

  async galvoRotaryTurn(steps: number, stepsPerRotation?: number) {
    return invoke<boolean>('galvo_rotary_turn', { steps, stepsPerRotation });
  },

  async galvoBurnRedDotTestSquare(params: {
    sizeMm: number;
    speedMmS: number;
    powerPct: number;
    frequencyKhz?: number | null;
    pulseWidthNs?: number | null;
    sourceId?: string | null;
  }) {
    return invoke<JobProgress>('galvo_burn_red_dot_test_square', {
      sizeMm: params.sizeMm,
      speedMmS: params.speedMmS,
      powerPct: params.powerPct,
      frequencyKhz: params.frequencyKhz ?? null,
      pulseWidthNs: params.pulseWidthNs ?? null,
      sourceId: params.sourceId ?? null,
    });
  },

  async galvoFrameRedDotTestSquare(
    sizeMm: number,
    offsetMm: [number, number],
    scalePct: [number, number],
  ) {
    return invoke<JobProgress | null>('galvo_frame_red_dot_test_square', {
      sizeMm,
      offsetMm,
      scalePct,
    });
  },

  async galvoFrameCenterCrosshair(
    target: GalvoCrosshairTarget = 'field_center',
    armLengthMm?: number | null,
  ) {
    return invoke<JobProgress | null>('galvo_frame_center_crosshair', {
      armLengthMm: armLengthMm ?? null,
      target,
    });
  },

  async frameGalvoRotaryCenterline() {
    return invoke<JobProgress | null>('frame_galvo_rotary_centerline');
  },

  async moveGalvoZAxis(deltaMm: number) {
    return invoke<{ offset_mm: number | null; completed: boolean }>('move_galvo_z_axis', { deltaMm });
  },

  async gcodeRotaryTestTurn(
    direction: 1 | -1,
    options?: {
      axis?: 'x' | 'y' | 'z' | 'a';
      mmPerRotation?: number;
      reverseDirection?: boolean;
    },
  ) {
    return invoke<void>('gcode_rotary_test_turn', {
      direction,
      axis: options?.axis,
      mmPerRotation: options?.mmPerRotation,
      reverseDirection: options?.reverseDirection,
    });
  },

  async bslHeightAction(profileId: string, action: HeightAction, update?: (value: HeightProgress) => void) {
    const progress = new Channel<HeightProgress>();
    progress.onmessage = value => update?.(value);
    return invoke<HeightResult>('bsl_height_action', { profileId, action, progress });
  },

  async autofocusBsl(source: string) {
    return invoke<{
      moves: number;
      travel_mm: number;
      residual_mm: number;
      test_reference?: boolean;
      pilot_check?: 'together' | 'separated' | 'unconfirmed';
    }>('autofocus_bsl', { source });
  },

  /** Save where the focus spot is now as one source's focus position. */
  async saveBslFocus(source: string, paired = false) {
    return invoke<BslFocusReference>('save_bsl_focus', { source, paired });
  },

  async confirmBslFocusController(key: string) {
    return invoke<BslFocusReference>('confirm_bsl_focus_controller', { key });
  },

  /** Read the session's focus targets. Retry requests a fresh controller read. */
  async bslFocusReference(retry = false) {
    return invoke<BslFocusReference>('bsl_focus_reference', { retry });
  },

  /**
   * Place the laser's own camera picture on the bed: frame one outline with the
   * positioning light, find it in the camera and save the alignment.
   */
  async alignBslCamera() {
    return invoke<CameraAlignment>('align_bsl_camera');
  },

  /** Hand the window's focus image to the autofocus run that asked for it. */
  async completeBslFocusFrame(requestId: string, image: Uint8Array) {
    return invoke<void>('complete_bsl_focus_frame', image, { headers: { 'request-id': requestId } });
  },

  async failBslFocusFrame(requestId: string, error: string) {
    return invoke<void>('fail_bsl_focus_frame', { requestId, error });
  },

  /** A frame given an id follows the artwork through `updateBslFrame`. */
  async previewBslFrame(
    projectId: string,
    frameMode: FrameMode = 'rectangular',
    frameId?: string,
    selectedObjectIds?: string[],
  ) {
    return invoke<void>('preview_bsl_frame', { projectId, frameMode, frameId, selectedObjectIds });
  },

  /**
   * Have a running BSL frame trace the open project as it is now. False when
   * its outline has not changed; a refused outline leaves the frame as it is.
   */
  async updateBslFrame(
    frameId: string,
    projectId: string,
    frameMode: FrameMode,
    selectedObjectIds?: string[],
  ) {
    return invoke<boolean>('update_bsl_frame', { frameId, projectId, frameMode, selectedObjectIds });
  },

  async rehearseBslFrame() {
    return invoke<BslFrameRehearsal>('rehearse_bsl_frame');
  },

  async rehearseBslArtwork() {
    return invoke<{
      groups: {
        source_id: string; strokes: number; segments: number;
        focus?: BslFocusSetting;
        estimated_pwm_high_us?: [number, number];
        source_output?: { output_bit: number; value: number; mask: number };
      }[];
      warnings: { message: string }[];
    }>('rehearse_bsl_artwork');
  },

  async beginUsbControllerConnection(
    device: Pick<LihuiyuUsbDeviceInfo, 'bus_id' | 'device_address' | 'port_numbers'>,
    selection: ControllerSelection,
    galvo: GalvoConnectionOptions | null = null,
  ): Promise<ControllerConnectionResult> {
    return invoke<ControllerConnectionResult>('begin_usb_controller_connection', {
      busId: device.bus_id,
      deviceAddress: device.device_address,
      portNumbers: device.port_numbers,
      selection,
      galvo,
    });
  },


  async continueControllerConnection(
    attemptId: string,
    selection: ControllerSelection,
    decision?: ControllerMismatchDecision,
  ): Promise<ControllerConnectionResult> {
    return invoke<ControllerConnectionResult>('continue_controller_connection', {
      attemptId,
      selection,
      decision,
    });
  },

  async disconnect(): Promise<void> {
    return invoke<void>('disconnect_machine');
  },

  async getMachineStatus(): Promise<MachineStatus> {
    return invoke<MachineStatus>('get_machine_status');
  },

  async getMachineCoordinatesValid(): Promise<boolean> {
    return invoke<boolean>('get_machine_coordinates_valid');
  },

  async getMachineRuntimeState(): Promise<MachineRuntimeState> {
    return invoke<MachineRuntimeState>('get_machine_runtime_state');
  },

  async getSessionState(): Promise<SessionState> {
    return invoke<SessionState>('get_session_state');
  },

  async home(): Promise<void> {
    return invoke<void>('machine_home');
  },

  /** Focus with the pin under the laser head. Resolves when the head is done moving. */
  async probeAutofocus(): Promise<void> {
    return invoke<void>('machine_probe_autofocus');
  },

  async unlock(): Promise<void> {
    return invoke<void>('machine_unlock');
  },

  async jog(
    xMm: number,
    yMm: number,
    feedRate: number,
    zMm?: number | null,
    continuous = false,
    previousStep?: string,
  ): Promise<string | null> {
    return invoke<string | null>('machine_jog', { xMm, yMm, zMm, feedRate, continuous, previousStep });
  },

  async jogCancel(): Promise<void> {
    return invoke<void>('machine_jog_cancel');
  },

  async runPreflightCheck(jobOptions?: SessionJobOptions): Promise<PreflightReport> {
    return invoke<PreflightReport>('run_preflight_check', { jobOptions });
  },

  async startJob(jobOptions?: SessionJobOptions, allowAdvisories = false, diagnosticMs?: number): Promise<JobProgress> {
    return invoke<JobProgress>('start_job', { jobOptions, allowAdvisories, ...(diagnosticMs ? { diagnosticMs } : {}) });
  },

  async getJobProgress(): Promise<JobProgress | null> {
    return invoke<JobProgress | null>('get_job_progress');
  },

  async pauseJob(): Promise<void> {
    return invoke<void>('pause_job');
  },

  async resumeJob(): Promise<void> {
    return invoke<void>('resume_job');
  },

  async cancelJob(expectedFrameId?: string): Promise<void> {
    if (expectedFrameId !== undefined) return invoke<void>('cancel_job', { expectedFrameId });
    return invoke<void>('cancel_job');
  },

  async finishFraming(frameId: string): Promise<void> {
    return invoke<void>('finish_framing', { frameId });
  },

  async getMachineProfiles(): Promise<MachineProfile[]> {
    return invoke<MachineProfile[]>('get_machine_profiles');
  },

  async saveMachineProfile(profile: MachineProfile): Promise<MachineProfile> {
    return invoke<MachineProfile>('save_machine_profile', { profile });
  },

  async previewCustomGcodeDialect(
    dialect: CustomGcodeDialect,
    sValueMax?: number,
  ): Promise<CustomGcodePreview> {
    return invoke<CustomGcodePreview>('preview_custom_gcode_dialect', {
      dialect,
      sValueMax,
    });
  },

  async pickMachineProfileImportPath(): Promise<string | null> {
    const selected = await open({
      title: `${i18n.t('menus.file.import')} ${i18n.t('dialog.device_settings.profile')}`,
      multiple: false,
      directory: false,
      filters: [
        {
          name: i18n.t('dialog.device_settings.profile'),
          extensions: [MACHINE_PROFILE_EXTENSION],
        },
      ],
    });
    return typeof selected === 'string' ? selected : null;
  },

  async pickMachineProfileExportPath(profileName: string): Promise<string | null> {
    const selected = await save({
      title: `${i18n.t('menus.file.export')} ${i18n.t('dialog.device_settings.profile')}`,
      defaultPath: machineProfileDefaultPath(profileName),
      filters: [
        {
          name: i18n.t('dialog.device_settings.profile'),
          extensions: [MACHINE_PROFILE_EXTENSION],
        },
      ],
    });
    return selected === null ? null : ensureMachineProfileExtension(selected);
  },

  async importMachineProfile(path: string): Promise<MachineProfile> {
    return invoke<MachineProfile>('import_machine_profile', { path });
  },

  async pickDeviceFileImportPath(): Promise<string | null> {
    const selected = await open({
      title: i18n.t('dialog.machine_profile.import_device_file'),
      multiple: false,
      directory: false,
      filters: [
        {
          name: i18n.t('dialog.machine_profile.device_file_filter'),
          extensions: DEVICE_FILE_EXTENSIONS,
        },
      ],
    });
    return typeof selected === 'string' ? selected : null;
  },

  async previewDeviceFileImport(path: string): Promise<DeviceFileImportReport> {
    return invoke<DeviceFileImportReport>('preview_device_file_import', { path });
  },

  async applyDeviceFileImport(profiles: MachineProfile[]): Promise<MachineProfile[]> {
    return invoke<MachineProfile[]>('apply_device_file_import', { profiles });
  },

  async pickGalvoConfigFilePath(): Promise<string | null> {
    // Do not apply an extension filter: EZCad2 markcfg7 and markcfg0 files
    // have no filename extension and would be greyed out on macOS.
    const selected = await open({
      title: i18n.t('dialog.galvo_config_import.button'),
      multiple: false,
      directory: false,
    });
    return typeof selected === 'string' ? selected : null;
  },

  async importGalvoConfigFile(path: string): Promise<GalvoConfigImportReport> {
    return invoke<GalvoConfigImportReport>('import_galvo_config_file', { path });
  },

  async applyGalvoConfigImport(
    config: ImportedGalvoConfig,
    profileId?: string | null,
  ): Promise<MachineProfile> {
    return invoke<MachineProfile>('apply_galvo_config_import', {
      config,
      profileId: profileId ?? null,
    });
  },

  async exportMachineProfile(profileId: string, path: string): Promise<void> {
    return invoke<void>('export_machine_profile', { profileId, path });
  },

  async deleteMachineProfile(profileId: string): Promise<void> {
    return invoke<void>('delete_machine_profile', { profileId });
  },

  async getMachineProfilePresets(): Promise<MachineProfilePreset[]> {
    return invoke<MachineProfilePreset[]>('get_machine_profile_presets');
  },

  async suggestMachineProfilePreset(): Promise<PresetSuggestion> {
    return invoke<PresetSuggestion>('suggest_machine_profile_preset');
  },

  async getMachineProfilePresetDiff(
    profileId: string,
    presetId: string,
  ): Promise<ProfileFieldDiff[]> {
    return invoke<ProfileFieldDiff[]>('get_machine_profile_preset_diff', { profileId, presetId });
  },

  async applyMachineProfilePreset(
    profileId: string,
    presetId: string,
    confirmDiff: boolean,
  ): Promise<ApplyPresetResult> {
    return invoke<ApplyPresetResult>('apply_machine_profile_preset', {
      profileId,
      presetId,
      confirmDiff,
    });
  },

  async setActiveProfile(profileId: string | null): Promise<void> {
    return invoke<void>('set_active_profile', { profileId });
  },

  async frameJob(
    frameMode?: FrameMode,
    selectedObjectIds?: string[],
    laserOnOverride = false,
    feedRate?: number,
    useVisibleSource?: boolean,
  ): Promise<JobProgress> {
    return invoke<JobProgress>('frame_job', {
      frameMode,
      selectedObjectIds,
      laserOnOverride,
      feedRate,
      ...(useVisibleSource !== undefined ? { useVisibleSource } : {}),
    });
  },

  /**
   * Have a continuous galvo frame trace the open project as it is now, from
   * its next lap. False when its outline has not changed; a refused outline
   * leaves the frame as it is.
   */
  async updateFrame(
    frameId: string,
    projectId: string,
    frameMode: FrameMode,
    selectedObjectIds?: string[],
    feedRate?: number,
  ): Promise<boolean> {
    return invoke<boolean>('update_frame', { frameId, projectId, frameMode, selectedObjectIds, feedRate });
  },

  async setFeedOverride(action: OverrideAction): Promise<void> {
    return invoke<void>('set_feed_override', { action });
  },

  async setSpindleOverride(action: OverrideAction): Promise<void> {
    return invoke<void>('set_spindle_override', { action });
  },

  async emergencyStop(): Promise<void> {
    return invoke<void>('emergency_stop');
  },

  async setWorkOrigin(): Promise<[number, number]> {
    return invoke<[number, number]>('set_work_origin');
  },

  async resetWorkOrigin(): Promise<void> {
    return invoke<void>('reset_work_origin');
  },

  async sendGcodeLine(line: string): Promise<void> {
    return invoke<void>('send_gcode_line', { line });
  },

  async getConsoleLog(): Promise<ConsoleEntry[]> {
    return invoke<ConsoleEntry[]>('get_console_log', { limit: 200 });
  },

  async clearConsoleLog(): Promise<void> {
    return invoke<void>('clear_console_log');
  },

  async getControllerInfo(): Promise<Record<string, string>> {
    return invoke<Record<string, string>>('get_controller_info');
  },

  async moveLaserTo(x: number, y: number, feedRate: number, z?: number | null): Promise<void> {
    return invoke<void>('move_laser_to', { x, y, z, feedRate });
  },

  async moveLaserToProjectPoint(
    x: number,
    y: number,
    feedRate: number,
    z?: number | null,
  ): Promise<void> {
    return invoke<void>('move_laser_to_project_point', { x, y, z, feedRate });
  },

  async moveLaserToMachine(
    x: number,
    y: number,
    feedRate: number,
    z?: number | null,
  ): Promise<void> {
    return invoke<void>('move_laser_to_machine', { x, y, z, feedRate });
  },

  async returnToHomedXY(feedRate: number): Promise<void> {
    return invoke<void>('return_to_homed_xy', { feedRate });
  },

  async laserFireStart(powerPercent?: number): Promise<LaserFireStartResult> {
    return invoke<LaserFireStartResult>('laser_fire_start', { powerPercent });
  },

  async laserFireKeepalive(token: string): Promise<void> {
    return invoke<void>('laser_fire_keepalive', { token });
  },

  async laserFireStop(token: string | null): Promise<void> {
    return invoke<void>('laser_fire_stop', { token });
  },

  async getSavedPositions(): Promise<SavedPosition[]> {
    return invoke<SavedPosition[]>('get_saved_positions');
  },

  async savePosition(
    name: string,
    x: number,
    y: number,
    z?: number | null,
  ): Promise<SavedPosition[]> {
    return invoke<SavedPosition[]>('save_position', { name, x, y, z });
  },

  async deleteSavedPosition(id: string): Promise<SavedPosition[]> {
    return invoke<SavedPosition[]>('delete_saved_position', { id });
  },

  async getGrblSettings(): Promise<Record<string, string>> {
    return invoke<Record<string, string>>('get_grbl_settings');
  },

  async setGrblSetting(key: number, value: number): Promise<void> {
    validateGrblSettingWrite(key, value);
    return invoke<void>('set_grbl_setting', { key, value });
  },

  async ruidaListFiles(): Promise<RuidaFileListResult> {
    return invoke<RuidaFileListResult>('ruida_list_files');
  },

  async ruidaSendJob(
    name: string,
    overwrite: boolean,
    jobOptions?: SessionJobOptions,
  ): Promise<RuidaSendJobResult> {
    return invoke<RuidaSendJobResult>('ruida_send_job', {
      name,
      overwrite,
      jobOptions,
    });
  },

  async ruidaRunFile(index: number, directoryId: string): Promise<JobProgress> {
    return invoke<JobProgress>('ruida_run_file', { index, directoryId });
  },

  async ruidaDeleteFiles(indices: number[], directoryId: string): Promise<RuidaDeleteFilesResult> {
    return invoke<RuidaDeleteFilesResult>('ruida_delete_files', { indices, directoryId });
  },

  async pickRuidaRdFilePath(): Promise<string | null> {
    const selected = await open({
      title: i18n.t('panels.machine.ruida_files.upload_rd_dialog_title'),
      multiple: false,
      directory: false,
      filters: [
        {
          name: i18n.t('file_dialogs.filter_ruida_rd'),
          extensions: ['rd'],
        },
      ],
    });
    return typeof selected === 'string' ? selected : null;
  },

  async ruidaUploadRdFile(
    path: string,
    name: string,
    overwrite: boolean,
  ): Promise<RuidaUploadRdResult> {
    return invoke<RuidaUploadRdResult>('ruida_upload_rd_file', {
      path,
      name,
      overwrite,
    });
  },

  async readRuidaSettings(): Promise<RuidaSettingValue[]> {
    return invoke<RuidaSettingValue[]>('read_ruida_settings');
  },

  async writeRuidaSettings(writes: RuidaSettingWriteItem[]): Promise<RuidaSettingsWriteResult> {
    return invoke<RuidaSettingsWriteResult>('write_ruida_settings', { writes });
  },

  async ruidaApplyRotarySettings(input?: RuidaRotaryApplyInput): Promise<RuidaRotaryApplyResult> {
    return invoke<RuidaRotaryApplyResult>('ruida_apply_rotary_settings', {
      input: input ?? null,
    });
  },

  async ruidaRotaryTestTurn(input?: RuidaRotaryTestTurnInput): Promise<RuidaRotaryTestTurnResult> {
    return invoke<RuidaRotaryTestTurnResult>('ruida_rotary_test_turn', {
      input: input ?? null,
    });
  },
};
