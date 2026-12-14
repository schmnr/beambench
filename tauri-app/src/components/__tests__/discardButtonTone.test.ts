import { describe, expect, it } from 'vitest';

/**
 * Every Discard button in the app has one neutral colour: the shared
 * Button's `default` tone (DialogButton's `secondary`, the same classes).
 * Red is for stop and alarm only, amber for held or cautionary machine
 * actions, and `quiet` is for the safe choice beside it (Keep editing), so a
 * Discard is never `danger`, `caution`, `quiet` or a hand-coloured raw
 * `<button>`.
 */
const sources = import.meta.glob<string>('../**/*.tsx', {
  eager: true,
  query: '?raw',
  import: 'default',
});

const NEUTRAL_TONES = new Set(['default', 'secondary']);
// A button's visible text that is a translated Discard label, such as
// `>{t('dialog.device_settings.discard')}` or `>{t('dialog.recovery.discard_all')}`.
const DISCARD_LABEL = />\s*\{t\('([\w.]*\.discard(?:_[a-z]+)?)'\)\}/g;
const BUTTON_OPEN = /<(Button|DialogButton|button)\b/g;
const BUTTON_CLOSE = /<\/(Button|DialogButton|button)>/g;

interface DiscardButton {
  file: string;
  key: string;
  element: string;
  tone: string;
  props: string;
}

function lastIndex(pattern: RegExp, text: string): { index: number; name: string } | null {
  let found: { index: number; name: string } | null = null;
  for (const match of text.matchAll(pattern)) found = { index: match.index ?? 0, name: match[1] };
  return found;
}

function findDiscardButtons(): DiscardButton[] {
  const buttons: DiscardButton[] = [];
  for (const [path, source] of Object.entries(sources)) {
    if (path.includes('__tests__') || path.endsWith('.test.tsx')) continue;
    for (const match of source.matchAll(DISCARD_LABEL)) {
      const before = source.slice(0, match.index);
      const open = lastIndex(BUTTON_OPEN, before);
      const close = lastIndex(BUTTON_CLOSE, before);
      // A Discard label that is not inside a button (a message line) is not a button.
      if (!open || (close && close.index > open.index)) continue;
      const props = before.slice(open.index);
      const tone =
        props.match(/tone=\{DIALOG_TONE\.(\w+)\}/)?.[1] ??
        props.match(/tone="(\w+)"/)?.[1] ??
        (open.name === 'DialogButton' ? 'secondary' : open.name === 'Button' ? 'default' : 'raw');
      buttons.push({ file: path.replace(/^\.\.\//, ''), key: match[1], element: open.name, tone, props });
    }
  }
  return buttons;
}

describe('Discard buttons', () => {
  const buttons = findDiscardButtons();

  it('finds the Discard buttons across the app', () => {
    const files = new Set(buttons.map((b) => b.file));
    expect(files).toContain('dialogs/DeviceSettingsDialog.tsx');
    expect(files).toContain('dialogs/UnsavedChangesDialog.tsx');
    expect(files).toContain('machine/MachineProfileDialog.tsx');
    expect(files).toContain('machine/MacrosWindow.tsx');
    expect(files).toContain('machine/MaterialLibrary.tsx');
    expect(files).toContain('settings/RecoveryDialog.tsx');
    expect(buttons.length).toBeGreaterThanOrEqual(10);
  });

  it('gives every Discard button the neutral secondary tone, never red, amber or quiet', () => {
    const offenders = buttons
      .filter((b) => b.element === 'button' || !NEUTRAL_TONES.has(b.tone) || /bb-error|bb-warning|red-/.test(b.props))
      .map((b) => `${b.file} ${b.key}: <${b.element}> tone ${b.tone}`);
    expect(offenders).toEqual([]);
  });
});
