const MAC_MODIFIERS: Record<string, string> = {
  ctrl: '⌘',
  alt: '⌥',
  shift: '⇧',
};

const MODIFIER_NAMES = new Set(['ctrl', 'alt', 'shift']);

/** Formats a hotkey spec such as `Ctrl+Shift+s` for display (symbols on macOS). */
export function formatHotkeyLabel(spec: string, isMac: boolean): string {
  // A trailing "+" key ("Ctrl++") would otherwise vanish in the split.
  const parts = spec.endsWith('++') ? [...spec.slice(0, -2).split('+'), '+'] : spec.split('+');
  const key = parts[parts.length - 1];
  const mods = parts.slice(0, -1).map((m) => m.toLowerCase()).filter((m) => MODIFIER_NAMES.has(m));
  const keyLabel = key.length === 1 ? key.toUpperCase() : key;
  if (!isMac) {
    const names = mods.map((m) => m[0].toUpperCase() + m.slice(1));
    return [...names, keyLabel].join('+');
  }
  // macOS shows modifiers in the order Control, Option, Shift, Command.
  // Spec "Ctrl" means the primary modifier, which is Command on macOS, so it comes last.
  const order = ['alt', 'shift', 'ctrl'];
  const symbols = order.filter((m) => mods.includes(m)).map((m) => MAC_MODIFIERS[m]);
  return `${symbols.join('')}${keyLabel}`;
}
