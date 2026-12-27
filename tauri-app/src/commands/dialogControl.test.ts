import { afterEach, describe, expect, it, vi } from 'vitest';
import { controlDialog, dialogSnapshot, draftControls, pointControls, registerDialog } from './dialogControl';
import { dialogAssist } from './dialogAssist';
import { testPenControls } from './testPenControls';
import type { GalvoProfileSettings } from '../types/machine';

function frame() {
  const node = document.createElement('div');
  node.dataset.bbDialogFrame = '';
  node.innerHTML = '<section role="dialog" aria-modal="true"></section>';
  document.body.append(node);
  return node;
}
const base = {
  name: 'editor', title: 'Editor', resize: vi.fn(),
  frame: { left: 0, top: 0, width: 300, height: 200 },
};
afterEach(() => { document.body.replaceChildren(); });

describe('dialog controls', () => {
  it('keeps a newer in-app prompt above an older portal on re-render', async () => {
    const portal = frame();
    registerDialog(portal, base);
    const id = dialogSnapshot()!.id!;
    const prompt = frame();
    document.body.prepend(prompt);
    registerDialog(prompt, { ...base, name: 'confirm' });
    registerDialog(portal, { ...base, title: 'Changed' });
    expect(dialogSnapshot()?.name).toBe('confirm');
    await expect(controlDialog({ kind: 'dialog', id, command: 'apply' })).rejects.toThrow('Dialog changed');
    prompt.remove();
    expect(dialogSnapshot()?.id).toBe(id);
  });

  it('advertises only available actions and rejects stale, hidden or inherited actions', async () => {
    const node = frame();
    const solve = vi.fn();
    registerDialog(node, { ...base, actions: { solve, disabled: undefined } });
    const id = dialogSnapshot()!.id!;
    expect(dialogSnapshot()!.commands).toEqual(['resize', 'solve']);
    const invoke = (command: string) => controlDialog({ kind: 'dialog', id, command });
    for (const command of ['constructor', 'toString', '__proto__', 'disabled', 'apply']) {
      await expect(invoke(command)).rejects.toThrow('Unavailable');
    }
    await invoke('solve');
    const prompt = document.createElement('div');
    prompt.setAttribute('role', 'alertdialog');
    node.firstElementChild!.append(prompt);
    expect(dialogSnapshot()?.commands).toEqual([]);
    await expect(invoke('solve')).rejects.toThrow('Dialog changed');
    prompt.remove();
    registerDialog(node, { ...base, name: 'other', actions: { solve } });
    await expect(invoke('solve')).rejects.toThrow('Dialog changed');
    expect(solve).toHaveBeenCalledOnce();
  });

  it('validates the profile limits and clears incompatible overrides on a source change', () => {
    const profile = { sources: [
      { id: 'a', kind: 'fiber', frequency_khz_min: 10, frequency_khz_max: 100, pulse_widths_ns: [20, 30] },
      { id: 'b', kind: 'diode', frequency_khz_min: 5, frequency_khz_max: 20 },
    ] } as GalvoProfileSettings;
    const update = vi.fn();
    const draft = draftControls({ step: 1 }, { step: vi.fn() });
    const controls = testPenControls(draft, profile, { source_id: 'a', frequency_khz: 30, pulse_width_ns: 20 }, update);
    expect(controls.editable).toEqual(['step', 'source_id', 'frequency_khz', 'pulse_width_ns']);
    expect(() => controls.change!('pulse_width_ns', 25)).toThrow();
    expect(() => controls.change!('frequency_khz', 105)).toThrow();
    expect(() => controls.change!('source_id', 'missing')).toThrow();
    expect(update).not.toHaveBeenCalled();
    controls.change!('source_id', 'b');
    expect(update).toHaveBeenCalledWith({ source_id: 'b', frequency_khz: null, pulse_width_ns: null });
  });

  it('preserves identity on rerender and checks field types, enum choices and point indices', async () => {
    const node = frame();
    const change = vi.fn();
    const controls = draftControls({ mode: 'x', status: true }, { mode: change }, undefined, { mode: ['x', 'y'] });
    registerDialog(node, { ...base, ...controls });
    const id = dialogSnapshot()!.id!;
    registerDialog(node, { ...base, ...controls });
    expect(dialogSnapshot()).toMatchObject({ id, editable: ['mode'], choices: { mode: ['x', 'y'] } });
    const set = (field: string, value: unknown) => controlDialog({ kind: 'dialog', id, command: 'change', field, value });
    await expect(set('mode', 'z')).rejects.toThrow();
    await expect(set('status', false)).rejects.toThrow();
    await set('mode', 'y');
    expect(change).toHaveBeenCalledWith('y');
    registerDialog(node, { ...base, ...pointControls([{ x: 1, y: 2 }], change, vi.fn(), vi.fn()) });
    await expect(set('1.x', 1)).rejects.toThrow();
    await expect(set('0.x', Infinity)).rejects.toThrow();
    await set('0.y', 5);
    expect(change).toHaveBeenCalledWith(0, { y: 5 });
  });
});

describe('read-only dialog calculations', () => {
  it('round-trips controller files and computes only changed registers', async () => {
    const settings = { $30: '500', $110: '222', $111: '444' };
    const doc = await dialogAssist('grbl_export', { settings });
    expect(await dialogAssist('grbl_import', { text: JSON.stringify(doc), settings: { ...settings, $30: '20' } }))
      .toMatchObject({ ok: true, values: [[30, 500]] });
    expect(await dialogAssist('grbl_profile', { settings })).toEqual({ s_value_max: 500, max_speed_mm_min: 222 });
    expect(await dialogAssist('grbl_calibrate', { current: 100, requested: 10, measured: 9 }))
      .toMatchObject({ ok: true, newStepsPerMm: 111.111 });
    expect(await dialogAssist('ruida_calibrate', { current: 10, requested: 10, measured: 9 }))
      .toMatchObject({ ok: true, newStepLengthUm: 9 });
    await expect(dialogAssist('grbl_calibrate', { current: null })).rejects.toThrow();
    await expect(dialogAssist('write_grbl_settings', { values: [] })).rejects.toThrow();
  });

  it('fits a nine-point grid and rejects incomplete measurements', async () => {
    const input = {
      lens: { offset_x_mm: 0, offset_y_mm: 0, rotation_deg: 0, work_area_mm: 100 },
      center: { x: 0, y: 0 },
      text: [-20, 0, 20].flatMap(x => [-20, 0, 20].map(y => [x, y, x + 1, y].join(' '))).join('\n'),
    };
    expect(await dialogAssist('bsl_alignment', input)).toMatchObject({ allowed: true, correction: { offset_x_mm: -1 } });
    await expect(dialogAssist('bsl_alignment', { ...input, text: '0 0 0 0' })).rejects.toThrow();
  });
});
