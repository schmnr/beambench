import { getCommandMetadata, hotkeyConflictsWithCommand, isReservedHotkey, type CustomHotkeys } from './commandRegistry';
import { normalizeHotkey } from '../utils/hotkeyMatch';
import { useMacroStore } from '../stores/macroStore';

export const editableCommands = getCommandMetadata().filter(command => command.editable);

export function bindHotkey(current: CustomHotkeys, key: string, value: unknown) {
  if (!editableCommands.some(c => c.id === key) || typeof value !== 'string') throw new Error('Unknown hotkey or command.');
  const next = { ...current };
  if (!value) {
    delete next[key];
    return next;
  }
  const hotkey = normalizeHotkey(value);
  if (!hotkey || isReservedHotkey(hotkey)) throw new Error('Incomplete or reserved hotkey.');
  next[key] = hotkey;
  const conflict = hotkeyConflictsWithCommand(key, hotkey, next);
  if (conflict) throw new Error('Hotkey conflicts with ' + conflict.id);
  if (useMacroStore.getState().macros.some(m => normalizeHotkey(m.hotkey) === hotkey)) throw new Error('Hotkey conflicts with a macro.');
  return next;
}
