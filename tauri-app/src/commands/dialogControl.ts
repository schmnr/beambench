import type { WindowFrame } from '../utils/windowFrame';

export interface DialogControls {
  /** Only opt in fields and actions that have no independent machine or account effects. */
  state?: unknown;
  apply?: () => void | Promise<void>;
  change?: (key: string, value: unknown) => void;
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
const ids = new WeakMap<HTMLElement, string>();
let sequence = 0;

export function registerDialog(node: HTMLElement, control: Control) {
  if (!ids.has(node)) ids.set(node, control.name + '-' + ++sequence);
  controls.set(node, control);
  return () => { controls.delete(node); };
}

function top() {
  const dialogs = document.querySelectorAll<HTMLElement>('[role="dialog"][aria-modal="true"]');
  const dialog = dialogs[dialogs.length - 1];
  if (!dialog) return null;
  const root = dialog.closest<HTMLElement>('[data-bb-dialog-frame]') ?? dialog;
  return { id: ids.get(root), control: controls.get(root), dialog };
}

export function dialogSnapshot() {
  const entry = top();
  if (!entry) return null;
  const c = entry.control;
  return {
    id: entry.id, name: c?.name ?? entry.dialog.dataset.testid, title: c?.title,
    frame: c?.frame, fields: c?.state,
    commands: [
      ...(c ? ['resize'] : []), ...(c?.close ? ['close'] : []),
      ...(c?.change ? ['change'] : []), ...(c?.apply ? ['apply'] : []),
      ...(c?.preview ? ['preview'] : []),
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
    state, apply,
    change(key, value) {
      const k = key as keyof T;
      const setter = Object.prototype.hasOwnProperty.call(setters, k) ? setters[k] : undefined;
      if (!setter || typeof value !== typeof state[k] || !['number', 'string', 'boolean'].includes(typeof value)
        || (typeof value === 'number' && !Number.isFinite(value)) || (choices?.[k] && !choices[k].includes(value as T[keyof T]))) {
        throw new Error('Unsupported dialog field or value: ' + key);
      }
      setter(value as T[keyof T]);
    },
  };
}

export function optionsControls<T extends object>(state: T, set: (value: T) => void, apply?: DialogControls['apply']) {
  return draftControls(state, Object.fromEntries(Object.keys(state).map(key => [
    key, (value: unknown) => set({ ...state, [key]: value }),
  ])) as { [K in keyof T]?: (value: T[K]) => void }, apply);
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
