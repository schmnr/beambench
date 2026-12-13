import { describe, expect, it } from 'vitest';
import { formatHotkeyLabel } from '../hotkeyLabel';

describe('formatHotkeyLabel', () => {
  it.each([
    ['Ctrl+s', true, '⌘S'], ['Ctrl+Shift+s', true, '⇧⌘S'], ['Ctrl+Alt+n', true, '⌥⌘N'], ['Alt+x', true, '⌥X'],
    ['Ctrl+s', false, 'Ctrl+S'], ['Ctrl+Shift+z', false, 'Ctrl+Shift+Z'], ['Backspace', false, 'Backspace'], ['Ctrl+,', true, '⌘,'],
  ])('%s on mac=%s is %s', (spec, mac, out) => expect(formatHotkeyLabel(spec, mac)).toBe(out));
});
