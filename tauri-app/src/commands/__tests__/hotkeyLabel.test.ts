import { describe, expect, it } from 'vitest';
import { formatHotkeyLabel } from '../hotkeyLabel';

describe('formatHotkeyLabel', () => {
  it.each([
    ['Ctrl+s', true, '⌘S'], ['Ctrl+Shift+s', true, '⇧⌘S'], ['Ctrl+Alt+n', true, '⌥⌘N'], ['Alt+x', true, '⌥X'],
    // macOS order is Control, Option, Shift, Command; spec Ctrl is Command.
    ['Alt+Shift+L', true, '⌥⇧L'], ['Ctrl+Alt+Shift+N', true, '⌥⇧⌘N'], ['Shift+Alt+Ctrl+n', true, '⌥⇧⌘N'],
    ['Ctrl+s', false, 'Ctrl+S'], ['Ctrl+Shift+z', false, 'Ctrl+Shift+Z'], ['Backspace', false, 'Backspace'], ['Ctrl+,', true, '⌘,'],
  ])('%s on mac=%s is %s', (spec, mac, out) => expect(formatHotkeyLabel(spec, mac)).toBe(out));
});
