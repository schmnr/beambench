import i18n from './index';
import type { FeedbackSourceContext } from '../types/feedback';
import { useAppStore } from '../stores/appStore';
import { useProjectStore } from '../stores/projectStore';
import { rasterMotionText } from './preflightText';

const SERIAL_OPEN_TIMEOUT = /\[serial_open_timeout\]\s+Could not open ([^:]+):/u;
const SERIAL_PORT_UNAVAILABLE = /\[serial_port_unavailable\]\s+Could not open ([^:]+):/u;
const SERIAL_DEVICE_NOT_FUNCTIONING =
  /\[serial_device_not_functioning\]\s+Could not start ([^:]+):/u;
const LIHUIYU_INCOMPATIBLE_WINDOWS_DRIVER = '[lihuiyu_incompatible_windows_driver]';
const GALVO_FIRST_USE_ACKNOWLEDGEMENT_REQUIRED = '[galvo_first_use_acknowledgement_required]';
const GALVO_OUTPUT_MAY_BE_ACTIVE = '[galvo_output_may_be_active]';
const JCZ_BOARD_NEEDS_FIRMWARE = '[jcz_board_needs_firmware]';
/** Linux refused the laser's USB port. A toast for it offers to allow it. */
export const USB_ACCESS_REFUSED = '[usb_access_refused]';
/** xTool V2 controller requested physical button-press pairing. */
export const XTOOL_V2_PAIRING_REQUIRED = '[xtool_v2_pairing_required]';
/** Aliencell Wi-Fi cannot stop an actively running or paused job in software. */
export const ALIENCELL_PHYSICAL_STOP_REQUIRED = '[aliencell_physical_stop_required]';
/** Aliencell Wi-Fi does not support software Pause, Resume, or Jog. */
export const ALIENCELL_WIFI_UNSUPPORTED = '[aliencell_wifi_unsupported]';
const USB_ACCESS_NOT_ALLOWED = '[usb_access_not_allowed]';
const USB_ACCESS_NO_PROMPT = '[usb_access_no_prompt]';
const RUIDA_UNKNOWN_VARIANT = '[ruida_unknown_variant]';
const RUIDA_PROBE_INCONCLUSIVE = '[ruida_probe_inconclusive]';
const RUIDA_USB_PROBE_INCONCLUSIVE = '[ruida_usb_probe_inconclusive]';
const RASTER_PLAN_TOO_COMPLEX = '[raster_plan_too_complex]';
const DEPTH_MAP_TOO_LARGE = '[depth_map_too_large]';
const GALVO_WOBBLE_INVALID = '[galvo_wobble_invalid]';
const GALVO_WOBBLE_TOO_LONG = '[galvo_wobble_too_long]';
const GALVO_WAIT_INVALID = '[galvo_wait_invalid]';
const GLOBAL_PASSES_INVALID = '[global_passes_invalid]';
const PARTS_WANTED_INVALID = '[parts_wanted_invalid]';
const SERIAL_RANGE_DONE = /\[serial_range_done\][^(]*\((-?\d+)\)/u;
const GLOBAL_PASSES_TOO_LARGE = '[global_passes_too_large]';
const HATCH_STEP_INVALID = '[hatch_step_invalid]';
const FOCUS_STEP_INVALID = '[focus_step_invalid]';
const FOCUS_STEP_TOO_FAR = '[focus_step_too_far]';
const FOCUS_LIFT_FAILED = '[focus_lift_failed]';
const CYLINDER_DIAMETER_INVALID = '[cylinder_diameter_invalid]';
const CYLINDER_OUT_OF_REACH =
  /\[cylinder_out_of_reach\] The artwork reaches ([\d.]+) mm from the centre line, but this object can take ([\d.]+) mm each side/u;
const CAMERA_THICKNESS_NEEDS_PATTERN = '[camera_thickness_needs_pattern]';
const CAMERA_THICKNESS_TOO_THICK = '[camera_thickness_too_thick]';
const JOB_PREPARATION_STOPPED = '[job_preparation_stopped]';
const SLEEP_PROTECTION_FAILED = '[sleep_protection_failed]';
const PROJECT_FILE_MISSING = '[project_file_missing]';
const SETTINGS_FILE_RECOVERED = '[settings_file_recovered]';
const SETTINGS_SAVE_FAILED = '[settings_save_failed]';
const MACRO_RUNNING = '[macro_running]';
const MACRO_LINE_FAILED =
  /\[macro_line_failed\] The macro stopped at line (\d+) \((.*)\): the controller answered (.+?)\. Later lines/u;
const MACRO_NO_REPLY =
  /\[macro_no_reply\] The controller did not answer line (\d+) \((.*)\) of the macro within (\d+) seconds/u;
const AUTOFOCUS_FAILED = /\[autofocus_failed\] Autofocus did not finish\. The laser answered (.+)\.$/u;
const AUTOFOCUS_UNFINISHED = '[autofocus_unfinished]';
const MACRO_INTERRUPTED = /\[macro_interrupted\] The macro was interrupted before line (\d+) /u;
const PROJECT_CHANGED_ON_DISK = '[project_changed_on_disk]';
const UPDATE_NEEDS_FIRST_WINDOW = '[update_needs_first_window]';
const UPDATE_CLOSE_OTHER_WINDOWS = '[update_close_other_windows]';
const SETTINGS_FOLDER_UNUSABLE = '[settings_folder_unusable]';
const PROJECT_FILE_DAMAGED = '[project_file_damaged]';
const MACHINE_PROFILES_REPAIRED = /\[machine_profiles_repaired\][^]*?defaults: (.+)\. Check them/u;
const LAYERS_MIGRATED_ON_OPEN = '[layers_migrated_on_open]';
const EDIT_INVALID_GEOMETRY = '[edit_invalid_geometry]';
const EDIT_INTERNAL_ERROR = '[edit_internal_error]';
const PROJECT_INVALID_VALUE = /\[project_invalid_value\](?: '(.+)' has an invalid size or position)?/u;
const PROJECT_TOO_NEW = /\[project_too_new\][^]*?Beam Bench (\S+?)\.\s/u;
const PROJECT_FROM_NEWER_APP = /\[project_from_newer_app\] This project was saved by Beam Bench (\S+?)\.\s/u;
const DXF_NO_USABLE_GEOMETRY =
  /^DXF import found no usable 2D vector geometry\.(?: Unsupported or malformed entities: (.+)\.)?$/u;
const DXF_SKIPPED_ENTITIES =
  /^DXF import skipped unsupported or malformed entities: (.+)\.$/u;
const PROJECT_PAGES_NOT_IMPORTED =
  /^\[project_pages_not_imported\] This project has (\d+) pages\. Only the page "(.*)" was imported\.$/su;
const ANY_STOP_WARNING =
  /\[(?:controller_connection_lost|emergency_stop_unconfirmed|aliencell_physical_stop_required)\]/u;
/**
 * macOS gives this error when Beam Bench is not allowed on the local network,
 * and when the laser is off or on another network. It cannot tell them apart.
 */
const MAC_NO_ROUTE_TO_HOST = /No route to host \(os error 65\)/u;
const PDF_NO_READABLE_PAGES =
  "Beam Bench couldn't find a readable page in this PDF. Try exporting the PDF again.";
const SERIAL_STATUS_WRITE_FAILED = /\[serial_status_write_failed\] Beam Bench opened (.+?) at \d+ baud /u;
const SERIAL_OPEN_NO_RESPONSE = '[serial_open_no_response]';
const SERIAL_PROTOCOL_UNRECOGNIZED = '[serial_protocol_unrecognized]';
const MANUAL_CONNECT_NO_STATUS = /\[(manual_connect_no_status|serial_open_no_response|serial_data_no_status)\] (.+?) opened at (\d+) baud/u;
const MANUAL_CONNECT_POWER_SCALE_UNCONFIRMED = '[manual_connect_power_scale_unconfirmed]';
const RASTER_MOTION_OFF_BED =
  /^\[raster_motion_off_bed\] Raster motion spans ([-\d.]+) to ([-\d.]+)mm on the 0 to ([\d.]+)mm ([XY]) axis \(([\d.]+)mm of overscan/u;
const SAFETY_TAG = /^\[(controller_connection_lost|emergency_stop_unconfirmed)\]/u;
/**
 * Safety phrases that must NEVER be replaced by generic USB troubleshooting
 * text, even when the backend error begins with a BSL handshake code
 * (for example `[bsl_status_timeout] ... Stop unconfirmed: ...`).
 */
const UNCONFIRMED_SAFETY_TEXT =
  /\b(?:stop unconfirmed|stop was sent|oscillator shutdown unconfirmed|shutdown is unconfirmed|work-light state is unconfirmed)\b/iu;
/**
 * BSL handshake codes only localize when they are the primary (leading) error
 * and no unconfirmed stop/shutdown safety warning is present anywhere in the
 * message.
 */
const BSL_HANDSHAKE_CODE =
  /^\[(bsl_status_timeout|bsl_state_unknown|bsl_unexpected_reply|bsl_setup_send_timeout|bsl_setup_receive_timeout|bsl_file_timeout)\]/u;
const EMBEDDED_BSL_CODE =
  /\[(bsl_status_timeout|bsl_state_unknown|bsl_unexpected_reply|bsl_setup_send_timeout|bsl_setup_receive_timeout|bsl_file_timeout|bsl_short_12b_(?:(?:idle|running)_pattern|m4_pattern_(?:4e|66|6e)|refusal))\]\s*/gu;
/** Any leading `[code]` tag: meant for matching here, never for display. */
const ERROR_CODE_TAG = /^\[[a-z0-9_]+\]\s*/u;

// Localize the affected control and retain the full device detail, including
// the input pin, polarity, controller filename and any shutdown instructions.
const controllerErrorLabels = new Map([
  ['galvo_io_detect_cancelled', 'dialog.device_settings.galvo_io_detect_pin'],
  ['galvo_io_detect_multiple', 'dialog.device_settings.galvo_io_detect_pin'],
  ['galvo_io_detect_timeout', 'dialog.device_settings.galvo_io_detect_pin'],
  ['galvo_io_stop_active', 'dialog.device_settings.galvo_io_stop_pin'],
  ['galvo_io_door_open', 'dialog.device_settings.galvo_io_door_pin'],
  ['galvo_io_read_failed', 'dialog.device_settings.galvo_io_title'],
  ['ruida_duplicate_file', 'panels.machine.ruida_files.filename_label'],
  ['ruida_storage_full', 'panels.machine.ruida_files.title'],
]);

/**
 * The messages users report most, found by the stable code the backend puts
 * in the sentence. `instruction` marks one that tells the user what to do
 * next: nothing is broken, so it offers no report button. When in doubt a
 * message is not an instruction and stays reportable.
 */
const REPORTED_MESSAGES: Record<string, { instruction: boolean }> = {
  grbl_restart: { instruction: false },
  grbl_resume_blocked: { instruction: true },
  no_active_machine_profile: { instruction: true },
  image_layer_images_only: { instruction: true },
  images_need_image_layer: { instruction: true },
  machine_zero_requires_home: { instruction: true },
  absolute_move_requires_home: { instruction: true },
  absolute_move_homing_disabled: { instruction: true },
  no_enabled_output_to_position: { instruction: true },
  user_origin_not_set: { instruction: true },
  current_position_unavailable: { instruction: true },
  frame_trace_too_many_shapes: { instruction: true },
  frame_trace_galvo_only: { instruction: true },
  frame_no_artwork: { instruction: true },
  frame_nothing_selected: { instruction: true },
  preferences_no_profiles: { instruction: true },
  preferences_connected: { instruction: true },
  preferences_select: { instruction: true },
  frame_position_unverified: { instruction: true },
  frame_coordinates_unknown: { instruction: true },
  frame_not_running: { instruction: true },
  machine_not_idle: { instruction: true },
  machine_not_connected: { instruction: true },
  machine_session_not_ready: { instruction: true },
  object_not_vector: { instruction: true },
  click_too_far_from_path: { instruction: true },
  remote_mode_local_control: { instruction: true },
  onboarding_scan_failed: { instruction: true },
  onboarding_job_active: { instruction: true },
  onboarding_no_baseline: { instruction: true },
  onboarding_port_not_in_diff: { instruction: true },
  onboarding_draft_model: { instruction: true },
  onboarding_draft_workspace: { instruction: true },
  onboarding_draft_power: { instruction: false },
  camera_permission_denied: { instruction: true },
  // A camera that is plugged in and not found may be a detection fault.
  camera_not_found: { instruction: false },
  network_grbl_no_status: { instruction: false },
  // A laser that reports active output, motion, or a pause while nobody is using it may be a
  // detection fault, so these stay reportable.
  controller_output_unconfirmed: { instruction: false },
  controller_output_active: { instruction: false },
  controller_busy_on_connect: { instruction: false },
  controller_paused_on_connect: { instruction: false },
  // PDF limits stay reportable: those reports show which files matter.
  pdf_unsupported_operator: { instruction: false },
  pdf_page_geometry_unsupported: { instruction: false },
  pdf_encrypted: { instruction: false },
  xtool_v2_pairing_required: { instruction: true },
  aliencell_physical_stop_required: { instruction: true },
  aliencell_wifi_unsupported: { instruction: true },
};
const MESSAGE_CODE = /\[([a-z0-9_]+)\]/u;
const PDF_OPERATOR = /drawing operator '([^']+)'/u;

/** Translated instructions shown this session, so a toast can recognize one. */
const instructionTexts = new Set<string>();

function asInstruction(text: string): string {
  // Bounded: parameters such as an object name make the texts open-ended.
  if (instructionTexts.size >= 256) instructionTexts.clear();
  instructionTexts.add(text);
  return text;
}

/**
 * Whether a displayed message is an instruction, not a possible fault.
 * True only for text this module produced for an instruction code.
 */
export function isInstructionMessage(message: string): boolean {
  return instructionTexts.has(message);
}

const focusProblems = {
  focus_starting: 'panels.machine.camera.focus_starting',
  focus_table_missing: 'panels.machine.camera.focus_no_height_table',
  focus_setup_required: 'dialog.device_settings.bsl_setup',
  focus_rotary: 'panels.machine.camera.focus_rotary',
  focus_multiple: 'panels.machine.camera.focus_multiple',
  focus_table_mismatch: 'panels.machine.camera.focus_table_mismatch',
  focus_invalid_distance: 'panels.machine.camera.focus_invalid_distance',
} as const;

export function focusProblem(detail: string) {
  return (Object.keys(focusProblems) as Array<keyof typeof focusProblems>)
    .find(code => detail.includes(`[${code}]`));
}

function localizeReportedMessage(normalized: string): string | undefined {
  const code = normalized.match(MESSAGE_CODE)?.[1];
  const entry = code ? REPORTED_MESSAGES[code] : undefined;
  if (!code || !entry) return undefined;
  const text = i18n.t(`errors.${code}`, {
    operator: normalized.match(PDF_OPERATOR)?.[1] ?? '',
  });
  return entry.instruction ? asInstruction(text) : text;
}

/**
 * Localize a raw backend error string for display to the user.
 *
 * Backend commands return plain English error strings across the IPC bridge.
 * We wrap them in a localized frame ("Operation failed: …") while preserving
 * the original detail verbatim. Known exact safety errors may get a friendlier
 * instruction, but we deliberately do NOT pattern-match keywords: backend
 * errors are often complete, meaningful sentences (e.g. rate-limit guidance),
 * and keyword matching mis-categorized them and discarded useful information.
 */
export function wrapBackendError(detail: string): string {
  const normalized = detail.replace(/^(?:Error:\s*|Operation failed:\s*)+/u, '');
  if (normalized.includes(GALVO_OUTPUT_MAY_BE_ACTIVE)) {
    return i18n.t('errors.galvo_output_may_be_active');
  }
  if (normalized.includes('[uv_frame_disabled]')) {
    return i18n.t('errors.uv_frame_disabled');
  }
  if (!UNCONFIRMED_SAFETY_TEXT.test(normalized) && !SAFETY_TAG.test(normalized)) {
    const problem = focusProblem(normalized);
    if (problem) return asInstruction(i18n.t(focusProblems[problem]));
    const bslHandshake = normalized.match(BSL_HANDSHAKE_CODE);
    if (bslHandshake) {
      if (normalized.includes('[bsl_short_12b_refusal]')) return i18n.t('errors.short_bsl_refusal');
      if (/\[bsl_short_12b_(?:(?:idle|running)_pattern|m4_pattern_(?:4e|66|6e))\]/u.test(normalized)) return i18n.t('errors.short_bsl');
      // Ignoring a request for a settings file is the same problem to a user.
      const code = bslHandshake[1] === 'bsl_file_timeout' ? 'bsl_setup_receive_timeout' : bslHandshake[1];
      return i18n.t(`errors.${code}`);
    }
  }
  const reported = localizeReportedMessage(normalized);
  if (reported) return reported;
  // Keep the original GRBL number for recovery, diagnostics and vendor lookups.
  const alarm = normalized.match(/^GRBL alarm ([1-9])$/u);
  if (alarm) return `GRBL ${alarm[1]} · ${i18n.t(`errors.grbl_alarm_${alarm[1]}`)}`;
  const serialFailure = normalized.match(/^Job streaming tick failed: GRBL error: transport error: (.+)$/u);
  if (serialFailure) return i18n.t('errors.grbl_connection_lost', { detail: serialFailure[1] });
  if (normalized.startsWith('[controller_connection_lost]') && normalized.includes('could not query ')) {
    return i18n.t('errors.grbl_connection_lost', { detail: normalized.replace(ERROR_CODE_TAG, '') });
  }
  if (
    MAC_NO_ROUTE_TO_HOST.test(normalized) &&
    !UNCONFIRMED_SAFETY_TEXT.test(normalized) &&
    !ANY_STOP_WARNING.test(normalized)
  ) {
    return i18n.t('errors.mac_network_unreachable');
  }
  const failedStatusWrite = normalized.match(SERIAL_STATUS_WRITE_FAILED);
  if (failedStatusWrite) {
    return i18n.t('errors.serial_status_write_failed', { port: failedStatusWrite[1] });
  }
  const manualNoStatus = normalized.match(MANUAL_CONNECT_NO_STATUS);
  if (manualNoStatus) {
    return i18n.t(manualNoStatus[1] === 'serial_data_no_status' ? 'errors.serial_data_no_status' : 'errors.manual_connect_no_status', {
      port: manualNoStatus[2],
      baud: manualNoStatus[3],
    });
  }
  if (normalized.includes(MANUAL_CONNECT_POWER_SCALE_UNCONFIRMED)) {
    return asInstruction(i18n.t('errors.manual_connect_power_scale_unconfirmed'));
  }
  if (normalized.includes(SERIAL_OPEN_NO_RESPONSE)) {
    return i18n.t('errors.serial_open_no_response');
  }
  if (normalized.includes(SERIAL_PROTOCOL_UNRECOGNIZED)) {
    return i18n.t('errors.serial_protocol_unrecognized');
  }
  if (normalized.includes('[stale_document]')) {
    return i18n.t('connected_library.errors.stale_document');
  }
  const rasterMotion = normalized.match(RASTER_MOTION_OFF_BED);
  if (rasterMotion) {
    const unit = useAppStore.getState().settings?.display_unit === 'inches' ? 'inches' : 'mm';
    return asInstruction(rasterMotionText(
      {
        lo: Number(rasterMotion[1]),
        hi: Number(rasterMotion[2]),
        limit: Number(rasterMotion[3]),
        axis: rasterMotion[4],
        margin: Number(rasterMotion[5]),
      },
      unit,
      useProjectStore.getState().project?.start_from ?? 'absolute_coords',
    ));
  }
  const openTimeout = normalized.match(SERIAL_OPEN_TIMEOUT);
  if (openTimeout) {
    return i18n.t('errors.serial_open_timeout', { port: openTimeout[1].trim() });
  }
  const unavailablePort = normalized.match(SERIAL_PORT_UNAVAILABLE);
  if (unavailablePort) {
    return i18n.t('errors.serial_port_unavailable', { port: unavailablePort[1].trim() });
  }
  const failedDevice = normalized.match(SERIAL_DEVICE_NOT_FUNCTIONING);
  if (failedDevice) {
    return i18n.t('errors.serial_device_not_functioning', { port: failedDevice[1].trim() });
  }
  if (normalized.includes(LIHUIYU_INCOMPATIBLE_WINDOWS_DRIVER)) {
    return i18n.t('errors.lihuiyu_incompatible_windows_driver');
  }
  if (normalized.includes(GALVO_FIRST_USE_ACKNOWLEDGEMENT_REQUIRED)) {
    return i18n.t('errors.galvo_first_use_acknowledgement_required');
  }
  if (normalized.includes(GALVO_OUTPUT_MAY_BE_ACTIVE)) {
    return i18n.t('errors.galvo_output_may_be_active');
  }
  if (normalized.includes('[uv_frame_disabled]')) {
    return i18n.t('errors.uv_frame_disabled');
  }
  if (normalized.includes(USB_ACCESS_REFUSED)) {
    return asInstruction(i18n.t('errors.usb_access_refused'));
  }
  if (normalized.includes(USB_ACCESS_NOT_ALLOWED)) {
    return asInstruction(i18n.t('errors.usb_access_not_allowed'));
  }
  if (normalized.includes(USB_ACCESS_NO_PROMPT)) {
    return asInstruction(i18n.t('errors.usb_access_no_prompt'));
  }
  if (normalized.includes(JCZ_BOARD_NEEDS_FIRMWARE)) {
    return i18n.t('controller_choice.galvo_needs_firmware');
  }
  if (normalized.includes(RUIDA_UNKNOWN_VARIANT)) {
    return i18n.t('errors.ruida_unknown_variant');
  }
  if (normalized.includes(RUIDA_PROBE_INCONCLUSIVE)) {
    return i18n.t('errors.ruida_probe_inconclusive');
  }
  if (normalized.includes(RUIDA_USB_PROBE_INCONCLUSIVE)) {
    return i18n.t('errors.ruida_usb_probe_inconclusive');
  }
  if (normalized.includes(RASTER_PLAN_TOO_COMPLEX)) {
    return asInstruction(i18n.t('errors.raster_plan_too_complex'));
  }
  if (normalized.includes(DEPTH_MAP_TOO_LARGE)) {
    return asInstruction(i18n.t('errors.depth_map_too_large'));
  }
  if (normalized.includes(GALVO_WOBBLE_INVALID)) {
    return asInstruction(i18n.t('errors.galvo_wobble_invalid'));
  }
  if (normalized.includes(GALVO_WAIT_INVALID)) {
    return asInstruction(i18n.t('errors.galvo_wait_invalid'));
  }
  if (normalized.includes(GALVO_WOBBLE_TOO_LONG)) {
    return asInstruction(i18n.t('errors.galvo_wobble_too_long'));
  }
  const serialRangeDone = SERIAL_RANGE_DONE.exec(normalized);
  if (serialRangeDone) {
    return asInstruction(i18n.t('errors.serial_range_done', { last: serialRangeDone[1] }));
  }
  if (normalized.includes(PARTS_WANTED_INVALID)) {
    return asInstruction(i18n.t('errors.parts_wanted_invalid'));
  }
  if (normalized.includes(GLOBAL_PASSES_INVALID)) {
    return asInstruction(i18n.t('errors.global_passes_invalid'));
  }
  if (normalized.includes(GLOBAL_PASSES_TOO_LARGE)) {
    return asInstruction(i18n.t('errors.global_passes_too_large'));
  }
  if (normalized.includes(CYLINDER_DIAMETER_INVALID)) {
    return asInstruction(i18n.t('errors.cylinder_diameter_invalid'));
  }
  const cylinderOutOfReach = normalized.match(CYLINDER_OUT_OF_REACH);
  if (cylinderOutOfReach) {
    const inches = useAppStore.getState().settings?.display_unit === 'inches';
    const length = (mm: string) =>
      inches ? `${(Number(mm) / 25.4).toFixed(3)} in` : `${Number(mm).toFixed(1)} mm`;
    return asInstruction(i18n.t('errors.cylinder_out_of_reach', {
      reach: length(cylinderOutOfReach[1]),
      limit: length(cylinderOutOfReach[2]),
    }));
  }
  if (normalized.includes(HATCH_STEP_INVALID)) {
    return asInstruction(i18n.t('errors.hatch_step_invalid'));
  }
  if (normalized.includes(FOCUS_STEP_INVALID)) {
    return asInstruction(i18n.t('errors.focus_step_invalid'));
  }
  if (normalized.includes(FOCUS_STEP_TOO_FAR)) {
    return asInstruction(i18n.t('errors.focus_step_too_far'));
  }
  if (normalized.includes(FOCUS_LIFT_FAILED)) {
    return asInstruction(i18n.t('errors.focus_lift_failed'));
  }
  if (normalized.includes(CAMERA_THICKNESS_NEEDS_PATTERN)) {
    return asInstruction(i18n.t('errors.camera_thickness_needs_pattern'));
  }
  if (normalized.includes(CAMERA_THICKNESS_TOO_THICK)) {
    return asInstruction(i18n.t('errors.camera_thickness_too_thick'));
  }
  if (normalized.startsWith(JOB_PREPARATION_STOPPED)) {
    return i18n.t('errors.job_preparation_stopped');
  }
  if (normalized.startsWith(SLEEP_PROTECTION_FAILED)) {
    return i18n.t('errors.sleep_protection_failed');
  }
  if (normalized.includes(PROJECT_FILE_MISSING)) {
    // Name the menus exactly as this language's menu bar shows them.
    return i18n.t('errors.project_file_missing', {
      recent: i18n.t('menus.recent_projects.label'),
      open: `${i18n.t('menus.file.label')} > ${i18n.t('menus.file.open')}`,
    });
  }
  if (normalized.startsWith(SETTINGS_FILE_RECOVERED)) {
    return i18n.t('errors.settings_file_recovered');
  }
  if (normalized.startsWith(SETTINGS_SAVE_FAILED)) {
    return i18n.t('errors.settings_save_failed');
  }
  if (normalized.includes(MACRO_RUNNING)) {
    return i18n.t('errors.macro_running');
  }
  const macroLineFailed = normalized.match(MACRO_LINE_FAILED);
  if (macroLineFailed) {
    return i18n.t('errors.macro_line_failed', {
      line: macroLineFailed[1],
      command: macroLineFailed[2],
      reason: macroLineFailed[3],
    });
  }
  const autofocusFailed = normalized.match(AUTOFOCUS_FAILED);
  if (autofocusFailed) {
    return i18n.t('errors.autofocus_failed', { reason: autofocusFailed[1] });
  }
  if (normalized.includes(AUTOFOCUS_UNFINISHED)) {
    return i18n.t('errors.autofocus_unfinished');
  }
  const macroNoReply = normalized.match(MACRO_NO_REPLY);
  if (macroNoReply) {
    return i18n.t('errors.macro_no_reply', {
      line: macroNoReply[1],
      command: macroNoReply[2],
      seconds: macroNoReply[3],
    });
  }
  const macroInterrupted = normalized.match(MACRO_INTERRUPTED);
  if (macroInterrupted) {
    return i18n.t('errors.macro_interrupted', { line: macroInterrupted[1] });
  }
  if (normalized.includes(PROJECT_CHANGED_ON_DISK)) {
    return i18n.t('errors.project_changed_on_disk');
  }
  if (normalized.includes(UPDATE_NEEDS_FIRST_WINDOW)) {
    return i18n.t('errors.update_needs_first_window');
  }
  if (normalized.includes(UPDATE_CLOSE_OTHER_WINDOWS)) {
    return i18n.t('errors.update_close_other_windows');
  }
  if (normalized.includes(SETTINGS_FOLDER_UNUSABLE)) {
    return i18n.t('errors.settings_folder_unusable');
  }
  if (normalized.includes(PROJECT_FILE_DAMAGED)) {
    return i18n.t('errors.project_file_damaged');
  }
  const repairedProfiles = normalized.match(MACHINE_PROFILES_REPAIRED);
  if (repairedProfiles) {
    // The backend quotes each name; show them as a plain list.
    const profiles = [...repairedProfiles[1].matchAll(/"([^"]*)"/gu)].map((m) => m[1]).join(', ');
    return i18n.t('errors.machine_profiles_repaired', { profiles: profiles || repairedProfiles[1] });
  }
  if (normalized.startsWith(LAYERS_MIGRATED_ON_OPEN)) {
    return i18n.t('errors.layers_migrated_on_open');
  }
  if (normalized.includes(EDIT_INVALID_GEOMETRY)) {
    return i18n.t('errors.edit_invalid_geometry');
  }
  if (normalized.includes(EDIT_INTERNAL_ERROR)) {
    return i18n.t('errors.edit_internal_error');
  }
  const invalidValue = normalized.match(PROJECT_INVALID_VALUE);
  if (invalidValue) {
    return invalidValue[1]
      ? i18n.t('errors.project_invalid_value_object', { name: invalidValue[1] })
      : i18n.t('errors.project_invalid_value');
  }
  const tooNew = normalized.match(PROJECT_TOO_NEW);
  if (tooNew) {
    return i18n.t('errors.project_too_new', { version: tooNew[1] });
  }
  const fromNewerApp = normalized.match(PROJECT_FROM_NEWER_APP);
  if (fromNewerApp) {
    return i18n.t('errors.project_from_newer_app', { version: fromNewerApp[1] });
  }
  const noUsableDxfGeometry = normalized.match(DXF_NO_USABLE_GEOMETRY);
  if (noUsableDxfGeometry) {
    return noUsableDxfGeometry[1]
      ? i18n.t('errors.dxf_no_usable_geometry_with_entities', {
          entities: noUsableDxfGeometry[1],
        })
      : i18n.t('errors.dxf_no_usable_geometry');
  }
  const pdfError = localizePdfImportError(normalized);
  if (pdfError) return pdfError;
  const cleanedDetail = (
    ERROR_CODE_TAG.test(normalized) ? normalized.replace(ERROR_CODE_TAG, '') : normalized
  ).replace(EMBEDDED_BSL_CODE, '');
  const safety = normalized.match(SAFETY_TAG);
  if (safety) {
    // Safety guidance in the user's language, with the controller detail.
    return i18n.t('errors.operation_failed_with_detail', {
      detail: i18n.t(`errors.${safety[1]}`, { detail: cleanedDetail }),
    });
  }
  const label = controllerErrorLabels.get(normalized.match(/^\[([a-z_]+)\]/u)?.[1] ?? '');
  if (label) {
    return i18n.t('errors.operation_failed_with_detail', {
      detail: `${i18n.t(label)} — ${cleanedDetail}`,
    });
  }
  return i18n.t('errors.operation_failed_with_detail', {
    detail: ERROR_CODE_TAG.test(normalized) || EMBEDDED_BSL_CODE.test(normalized)
      ? cleanedDetail
      : detail,
  });
}

/** Localize known import warnings while preserving useful unknown details. */
/**
 * Localize a backend message shown where the context already says something
 * failed (a failed job's banner or progress bar): known codes are
 * translated, anything else is shown as-is without an "Operation failed" frame.
 */
export function localizeBackendMessage(detail: string): string {
  const wrapped = wrapBackendError(detail);
  const normalized = detail
    .replace(/^(?:Error:\s*|Operation failed:\s*)+/u, '')
    .replace(ERROR_CODE_TAG, '')
    .replace(EMBEDDED_BSL_CODE, '');
  const unknownFrames = [detail, normalized].map((value) =>
    i18n.t('errors.operation_failed_with_detail', { detail: value }),
  );
  return unknownFrames.includes(wrapped) ? normalized : wrapped;
}

export function localizePdfImportError(detail: string): string | undefined {
  if (detail.replace(/^Error:\s*/u, '') === PDF_NO_READABLE_PAGES) {
    return i18n.t('import.pdf_page.no_readable_pages');
  }
  if (/\[pdf_[a-z_]+\]/u.test(detail)) {
    return localizeReportedMessage(detail);
  }
}

export function localizeImportWarning(warning: string): string {
  const skippedDxfEntities = warning.match(DXF_SKIPPED_ENTITIES);
  if (skippedDxfEntities) {
    return i18n.t('notifications.dxf_skipped_entities', {
      entities: skippedDxfEntities[1],
    });
  }
  const skipped = warning.match(/^\[unsupported_sublayer\] Layer (\d+) /u);
  if (skipped) return i18n.t('notifications.unsupported_sublayer', { layer: skipped[1] });
  const galvo = warning.match(/^\[galvo_settings_not_imported\] .* layer (\d+) /u);
  if (galvo) return i18n.t('notifications.galvo_settings_not_imported', { layer: galvo[1] });
  const hidden = warning.match(/^\[pdf_hidden_layers\] (\d+) /u);
  if (hidden) return i18n.t('notifications.pdf_hidden_layers', { count: Number(hidden[1]) });
  const pages = warning.match(PROJECT_PAGES_NOT_IMPORTED);
  if (pages) {
    return i18n.t('notifications.project_pages_not_imported', {
      count: Number(pages[1]),
      page: pages[2],
    });
  }
  return warning;
}

/** Read the useful message from either a structured Tauri error or a legacy error. */
export function backendErrorMessage(error: unknown): string {
  if (
    typeof error === 'object' &&
    error !== null &&
    'message' in error &&
    typeof error.message === 'string'
  ) {
    return error.message;
  }
  return String(error);
}

function structuredErrorRecord(error: unknown): Record<string, unknown> | null {
  if (typeof error === 'object' && error !== null) {
    return error as Record<string, unknown>;
  }
  if (typeof error !== 'string') return null;
  try {
    const parsed: unknown = JSON.parse(error);
    return typeof parsed === 'object' && parsed !== null
      ? (parsed as Record<string, unknown>)
      : null;
  } catch {
    return null;
  }
}

/** Preserve safe structured backend fields for an opt-in diagnostic report. */
export function backendErrorReportContext(
  error: unknown,
): Pick<FeedbackSourceContext, 'error_code' | 'error_details'> {
  const record = structuredErrorRecord(error);
  return {
    error_code: typeof record?.code === 'string' ? record.code : null,
    error_details: record?.details ?? null,
  };
}
