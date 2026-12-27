import type { WindowFrame } from '../utils/windowFrame';

export interface DialogControls {
  /** Expose only explicit controls. Route independent effects through their
   * permission-checked operations, never through generic DOM events. */
  actions?: Record<string, (() => void | Promise<void>) | undefined>;
  editable?: string[];
  choices?: object;
  state?: unknown;
  apply?: () => void | Promise<void>;
  change?: (key: string, value: unknown) => void | Promise<void>;
  preview?: (request: PreviewControl) => void;
}
export type PreviewControl = {
  kind: 'preview'; id: string; transport?: string; seconds?: number; speed?: number; travel?: boolean;
};
type Control = DialogControls & {
  name: string; title: string; close?: () => void; frame: WindowFrame;
  resize: (frame: WindowFrame) => void;
};
export type DialogRequest = PreviewControl |
  {kind: 'dialog'; id: string; command: string; field?: string; value?: unknown; frame?: WindowFrame}
  | {kind: 'discard'; id: string};

const controls = new WeakMap<HTMLElement, Control>();
const ids = new WeakMap<HTMLElement, { name: string; id: string; order: number }>();
let sequence = 0;

export function registerDialog(node: HTMLElement, control: Control) {
  if (ids.get(node)?.name !== control.name) {
    ids.set(node, { name: control.name, id: control.name + '-' + ++sequence, order: sequence });
  }
  controls.set(node, control);
  return () => { controls.delete(node); };
}

function top() {
  const dialogs = document.querySelectorAll<HTMLElement>('[role="dialog"][aria-modal="true"], [role="alertdialog"]');
  // Portals can put an older dialog after a newer one in document order.
  // A nested or unregistered prompt must always hide the parent's controls.
  let current: { order: number; id?: string; control?: Control; dialog: HTMLElement } | null = null;
  for (const dialog of dialogs) {
    const root = dialog.parentElement?.matches('[data-bb-dialog-frame]') ? dialog.parentElement : dialog;
    const entry = ids.get(root);
    const control = controls.get(root);
    const order = entry && control ? entry.order : Infinity;
    if (!current || current.dialog.contains(dialog) || order >= current.order) {
      current = { order, id: entry?.id, control, dialog };
    }
  }
  return current;
}

// Independently authorized operations for tasks that also work without driving
// the visible dialog. The host catalog describes their fields and permissions.
export const dialogOperations: Record<string, string[]> = {
  'device-settings-dialog': ['get_grbl_settings', 'read_ruida_settings', 'workspace_assist', 'write_grbl_settings',
    'write_ruida_settings', 'save_machine_profile', 'controller_backups', 'restore_controller_backup'],
  'machine-profile-dialog': ['save_machine_profile', 'import_machine_profile', 'export_machine_profile'],
  'camera-window': ['workspace_live_camera', 'capture_camera_frame', 'select_camera_device'],
  'camera-alignment-dialog': ['solve_camera_alignment', 'solve_pattern_alignment', 'align_bsl_camera', 'reset_camera_alignment'],
  'camera-calibration-dialog': ['solve_camera_calibration', 'save_camera_calibration', 'reset_camera_calibration'],
  'galvo-red-dot-wizard': ['galvo_burn_red_dot_test_square', 'galvo_frame_red_dot_test_square', 'set_galvo_pointer'],
  'galvo-field-cal-dialog': ['galvo_field_cal_plan_sheet', 'galvo_field_cal_save_sheet_pdf', 'galvo_field_cal_save_sheet_png',
    'galvo_field_cal_save_burn_svg', 'galvo_frame_field_cal_pattern', 'galvo_burn_field_cal_pattern', 'galvo_field_cal_analyze_photo',
    'galvo_field_cal_solve_photo', 'galvo_field_cal_solve_ruler', 'galvo_field_cal_export_jcz_cor', 'galvo_field_cal_export_bsl_lens_map'],
  'height-wizard': ['bsl_height_action', 'bsl_height_points', 'step_bsl_lift'],
  'qt-g3-focus-dialog': ['bsl_focus_reference', 'save_bsl_focus'],
  'qt-material-dialog': ['workspace_assist', 'save_material_preset'],
  'laser-onboarding-dialog': ['onboarding_capture_baseline', 'onboarding_capture_attached', 'onboarding_observe',
    'workspace_assist', 'onboarding_stage_dossier', 'preview_onboarding_report', 'submit_discovery_report'],
  'feedback-report-dialog': ['preview_feedback_report', 'save_feedback_report', 'submit_feedback_report'],
  'recovery-dialog': ['check_recovery_files', 'restore_recovery', 'discard_recovery_file'],
  'print-dialog': ['list_printers', 'render_print_document', 'print_to_printer'],
  'settings-dialog': ['workspace_preferences', 'export_preferences', 'import_preferences', 'reset_preferences'],
  'about-dialog': ['get_build_info', 'open_external_url'],
  'update-dialog': ['workspace_update_status', 'workspace_update'],
  'adjust-image-dialog': ['auto_adjust_image', 'get_image_presets', 'save_image_preset', 'delete_image_preset'],
  'ruida-send-job-dialog': ['ruida_send_job'],
  'virtual-machine-center': ['virtual_machine_matrix', 'virtual_machine_trace'],
};

export function dialogSnapshot() {
  const entry = top();
  if (!entry) return null;
  const c = entry.control;
  return {
    id: entry.id, name: c?.name ?? entry.dialog.dataset.testid, title: c?.title,
    operations: c && dialogOperations[c.name],
    frame: c?.frame, fields: c?.state, editable: c?.editable, choices: c?.choices,
    commands: [
      ...(c ? ['resize'] : []), ...(c?.close ? ['close'] : []),
      ...(c?.change && c.editable?.length !== 0 ? ['change'] : []), ...(c?.apply ? ['apply'] : []),
      ...(c?.preview ? ['preview'] : []),
      ...Object.entries(c?.actions ?? {}).filter(([, fn]) => !!fn).map(([key]) => key),
      ...(c?.name === 'unsaved-changes-dialog' && c.close ? ['discard'] : []),
    ],
  };
}

export async function controlDialog(request: DialogRequest) {
  const entry = top();
  const c = entry?.control;
  if (!c || !request.id || request.id !== entry?.id) throw new Error('Dialog changed. Read workspace_state again.');
  if (request.kind === 'preview' && c.preview) return c.preview(request);
  if (request.kind === 'discard' && c.name === 'unsaved-changes-dialog' && c.close) {
    const discard = entry.dialog.querySelector<HTMLButtonElement>('[data-discard-project]');
    if (discard && !discard.disabled) return discard.click();
  }
  if (request.kind === 'dialog') {
    if (request.command === 'close' && c.close) return c.close();
    if (request.command === 'apply' && c.apply) return c.apply();
    if (request.command === 'change' && c.change && request.field) return c.change(request.field, request.value);
    if (request.command === 'resize' && request.frame) {
      const { left, top, width, height } = request.frame;
      if (![left, top, width, height].every(Number.isFinite) || width <= 0 || height <= 0) {
        throw new Error('Expected left, top, width and height in pixels.');
      }
      return c.resize({ left, top, width, height });
    }
    if (c.actions && Object.prototype.hasOwnProperty.call(c.actions, request.command)) {
      const run = c.actions[request.command];
      if (run) return run();
    }
  }
  throw new Error('Unavailable dialog action. Read dialog.commands or use the direct operation.');
}

/** Expose only declared draft values. Buttons elsewhere in the dialog never
 * become clickable as a side effect of exposing an editor. */
export function draftControls<T extends object>(
  state: T,
  setters: { [K in keyof T]?: (value: T[K]) => void },
  apply?: DialogControls['apply'],
  choices?: { [K in keyof T]?: readonly T[K][] },
): DialogControls {
  return {
    state, apply, choices,
    editable: Object.keys(setters).filter(k => setters[k as keyof T] && ['number', 'string', 'boolean'].includes(typeof state[k as keyof T])),
    change(key, value) {
      const k = key as keyof T;
      const setter = Object.prototype.hasOwnProperty.call(setters, k) ? setters[k] : undefined;
      if (!setter || typeof value !== typeof state[k] || !['number', 'string', 'boolean'].includes(typeof value)
        || (typeof value === 'number' && !Number.isFinite(value)) || (choices?.[k] && !choices[k].includes(value as T[keyof T]))) {
        throw new Error('Unsupported dialog field or value: ' + key);
      }
      return setter(value as T[keyof T]);
    },
  };
}

export function serialStep(value: number) {
  if (value === 0) throw new Error('Serial step must be nonzero.');
  return inRange(value, -1e6, 1e6, true);
}

export function inRange(value: number, min: number, max: number, integer = false) {
  if (value < min || value > max || !Number.isFinite(value) || (integer && !Number.isInteger(value))) {
    throw new Error('Expected ' + (integer ? 'an integer' : 'a number') + ' between ' + min + ' and ' + max + '.');
  }
  return value;
}

/** A point in the calibration table is addressed as "0.camera_x", etc. */
export function pointControls<T extends object>(
  points: T[], update: (index: number, patch: Partial<T>) => void,
  add: () => void, remove: (index: number) => void,
) {
  const fields: Record<string, number> = {};
  const setters: Record<string, (v: number) => void> = {};
  const actions: Record<string, () => void> = { add };
  points.forEach((point, i) => {
    for (const [key, value] of Object.entries(point)) {
      if (typeof value !== 'number') continue;
      const field = i + '.' + key;
      fields[field] = value;
      setters[field] = v => update(i, { [key]: v } as Partial<T>);
    }
    if (points.length > 3) actions['remove_' + i] = () => remove(i);
  });
  return { ...draftControls(fields, setters), actions };
}

export function optionsControls<T extends object>(state: T, set: (value: T) => void, apply?: DialogControls['apply'],
  choices?: { [K in keyof T]?: readonly T[K][] }) {
  return draftControls(state, Object.fromEntries(Object.keys(state).map(key => [
    key, (value: unknown) => set({ ...state, [key]: value }),
  ])) as { [K in keyof T]?: (value: T[K]) => void }, apply, choices);
}

// CLI protocol values and errors, never shown in the desktop dialog.
export const agentBooleanOptions = ['union', 'subtract', 'intersection', 'weld', 'exclude'] as const;
export const agentClosingOptions = ['move_ends_together', 'join_with_line'] as const;
export const agentTransport: readonly string[] = ['play', 'pause', 'start', 'end', 'next', 'previous'] as const;
export const agentTransportError = () => new Error('Expected play, pause, start, end, next or previous.');
export const agentPreviewError = () => new Error('Preview is not ready.');
export const agentSpeedError = () => new Error('Use a speed from dialog.fields.speeds.');
export const agentTimeError = () => new Error('Time is outside the preview.');
export const agentPrintModes = ['black', 'color'] as const;
export const agentPrintAppearances = ['operation', 'outline'] as const;
export const agentPreferenceError = () => new Error('Unknown or busy preference.');
export const agentPreferenceTypeError = () => new Error('Use settings update for structured preferences or supply a matching value.');
