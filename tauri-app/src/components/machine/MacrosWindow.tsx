import { ToolButton } from '../shared/ToolButton';
import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { save, open } from '@tauri-apps/plugin-dialog';
import { useTranslation } from 'react-i18next';

import { useMacroStore } from '../../stores/macroStore';
import { useNotificationStore } from '../../stores/notificationStore';
import { wrapBackendError } from '../../i18n/errors';
import type { MacroDefinition } from '../../types/macro';
import { hotkeysConflict } from '../../utils/hotkeyMatch';
import { usePanelHost } from '../../panels';
import { Download, Upload, Command, Pencil, Play, Trash2, TriangleAlert } from '../../icons';
import { Button } from '../shared/Button';
import { EmptyState } from '../shared/EmptyState';
import { macroIconName, macroIcons } from './macroIcons';
import { IconButton } from '../shared/IconButton';
import { TextArea } from '../shared/TextArea';
import { TextInput } from '../shared/TextInput';
import { Toggle } from '../shared/Toggle';
import { MachineStateBanner } from './MachineStateBanner';

/** Built-in keyboard shortcuts that macros should not override. */
const BUILTIN_HOTKEYS = [
  'Ctrl+Z', 'Ctrl+Y', 'Ctrl+Shift+Z',
  'Ctrl+C', 'Ctrl+X', 'Ctrl+V',
  'Ctrl+A', 'Ctrl+D', 'Ctrl+G', 'Ctrl+Shift+G',
  'Ctrl+S', 'Ctrl+Shift+S', 'Ctrl+N', 'Ctrl+O',
  'Ctrl+E', 'Ctrl+Shift+E',
  'Delete', 'Backspace', 'Escape',
  'V', 'M', 'N', 'P', 'L', 'R', 'T', 'E', 'H', 'B',
] as const;

export function MacrosWindow(): React.ReactElement {
  const { t } = useTranslation();
  const { orientation } = usePanelHost();
  const { macros, loadMacros, saveMacro, deleteMacro, runMacro } = useMacroStore();

  const [editingId, setEditingId] = useState<string | null>(null);
  const [editingMacro, setEditingMacro] = useState<MacroDefinition | null>(null);
  const [editName, setEditName] = useState('');
  const [editDesc, setEditDesc] = useState('');
  const [editCommands, setEditCommands] = useState('');
  const [editHotkey, setEditHotkey] = useState('');
  const [editToolbar, setEditToolbar] = useState(false);
  const [editIcon, setEditIcon] = useState<keyof typeof macroIcons>('Play');
  const [pendingEditMacro, setPendingEditMacro] = useState<MacroDefinition | null>(null);

  const getHotkeyConflict = (hotkey: string): string | null => {
    if (!hotkey.trim()) return null;
    const normalized = hotkey.trim();
    const builtInConflict = BUILTIN_HOTKEYS.find((reserved) => hotkeysConflict(reserved, normalized));
    if (builtInConflict) {
      return t('panels.machine.macros.conflicts_with_builtin_shortcut', { shortcut: builtInConflict });
    }
    const otherMacro = (macros ?? []).find(
      (m) => m.id !== editingId && hotkeysConflict(m.hotkey, normalized),
    );
    if (otherMacro) return t('panels.machine.macros.conflicts_with_macro', { name: otherMacro.name });
    return null;
  };

  useEffect(() => {
    loadMacros();
  }, [loadMacros]);

  const hasUnsavedChanges = editingMacro !== null && (
    editName !== editingMacro.name ||
    editDesc !== (editingMacro.description ?? '') ||
    editCommands !== (editingMacro.commands ?? []).join('\n') ||
    editHotkey !== (editingMacro.hotkey ?? '') ||
    editIcon !== macroIconName(editingMacro.toolbar_icon) ||
    editToolbar !== (editingMacro.show_in_toolbar ?? false)
  );

  function handleAdd(): void {
    void saveMacro({
      id: crypto.randomUUID(),
      name: t('panels.machine.macros.new_macro'),
      commands: [],
      description: '',
    });
  }

  function beginEditing(macro: MacroDefinition): void {
    setPendingEditMacro(null);
    setEditingId(macro.id);
    setEditingMacro(macro);
    setEditName(macro.name);
    setEditDesc(macro.description ?? '');
    setEditCommands((macro.commands ?? []).join('\n'));
    setEditHotkey(macro.hotkey ?? '');
    setEditToolbar(macro.show_in_toolbar ?? false);
    setEditIcon(macroIconName(macro.toolbar_icon));
  }

  function handleEdit(macro: MacroDefinition): void {
    if (editingId !== null && editingId !== macro.id && hasUnsavedChanges) {
      setPendingEditMacro(macro);
      return;
    }
    beginEditing(macro);
  }

  async function handleSave() {
    if (editingId === null) return;
    const hotkeyConflict = getHotkeyConflict(editHotkey);
    if (hotkeyConflict) {
      useNotificationStore.getState().push(hotkeyConflict, 'error');
      return;
    }
    const saved = await saveMacro({
      id: editingId,
      name: editName,
      commands: editCommands.split('\n').filter(Boolean),
      description: editDesc,
      hotkey: editHotkey.trim() || undefined,
      show_in_toolbar: editToolbar,
      toolbar_icon: editIcon === 'Play' ? undefined : editIcon,
    });
    if (saved) {
      setEditingId(null);
      setEditingMacro(null);
    }
  }

  function handleCancel(): void {
    setEditingId(null);
    setEditingMacro(null);
  }

  async function handleExportMacros() {
    try {
      const path = await save({
        filters: [{ name: 'JSON', extensions: ['json'] }],
        defaultPath: 'macros.json',
      });
      if (!path) return;
      await invoke('export_macros', { path });
      useNotificationStore.getState().push(t('panels.machine.macros.macros_exported'), 'success');
    } catch (e) {
      useNotificationStore.getState().push(wrapBackendError(String(e)), 'error');
    }
  }

  async function handleImportMacros() {
    try {
      const selected = await open({
        filters: [{ name: 'JSON', extensions: ['json'] }],
        multiple: false,
      });
      if (selected === null || Array.isArray(selected)) return;
      await invoke('import_macros', { path: selected });
      await loadMacros();
      useNotificationStore.getState().push(t('panels.machine.macros.macros_imported'), 'success');
    } catch (e) {
      useNotificationStore.getState().push(wrapBackendError(String(e)), 'error');
    }
  }

  const macroList = macros ?? [];
  const addMacroButton = (
    <Button tone="primary" onClick={handleAdd}>
      {t('panels.machine.macros.add_macro')}
    </Button>
  );

  return (
    <div className={orientation === 'wide' ? 'bb-bottom-worklist text-label' : 'space-y-1.5 px-2 pb-2 text-label'}>
      <div className="space-y-1.5" data-worklist-tools>
      {pendingEditMacro && (
        <MachineStateBanner
          tone="paused"
          icon={<TriangleAlert size={14} />}
          title={t('panels.machine.macros.discard_unsaved_changes')}
        >
          <span className="mt-2 flex flex-wrap justify-end gap-1.5">
            <Button tone="quiet" onClick={() => setPendingEditMacro(null)}>
              {t('panels.machine.macros.keep_editing')}
            </Button>
            <Button
              onClick={() => {
                const macro = pendingEditMacro;
                if (macro) beginEditing(macro);
              }}
            >
              {t('panels.machine.macros.discard')}
            </Button>
          </span>
        </MachineStateBanner>
      )}
      <div className="flex flex-wrap items-center justify-center gap-1.5">
        {macroList.length > 0 && addMacroButton}
        <ToolButton label={t('panels.machine.macros.import')} icon={<Upload size={16} aria-hidden />}
          data-testid="import-macros"
          onClick={() => void handleImportMacros()} />
        <ToolButton label={t('panels.machine.macros.export')} icon={<Download size={16} aria-hidden />}
          data-testid="export-macros"
          onClick={() => void handleExportMacros()} />
      </div>
      </div>
      <div className="space-y-1.5" data-worklist-content>
      {macroList.length === 0 && (
        <EmptyState
          icon={<Command size={24} />}
          title={t('panels.macros.empty_title')}
          hint={t('panels.macros.empty_hint')}
          action={<div className="mt-1 w-full">{addMacroButton}</div>}
        />
      )}
      {macroList.map((macro) => (
        <div
          key={macro.id}
          className="flex items-center gap-1 rounded-bb-control bg-bb-surface-2 p-1 shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))]"
        >
          {editingId === macro.id ? (
            <div className="flex-1 space-y-1 px-1">
              <TextInput
                label={t('panels.machine.macros.name')}
                value={editName}
                onChange={setEditName}
              />
              <TextInput
                label={t('panels.machine.macros.description')}
                value={editDesc}
                onChange={setEditDesc}
              />
              <TextArea
                label={t('panels.machine.macros.gcode_placeholder')}
                value={editCommands}
                onChange={setEditCommands}
                rows={4}
                monospace
              />
              <TextInput
                label={t('panels.machine.macros.hotkey_placeholder')}
                value={editHotkey}
                onChange={setEditHotkey}
                data-testid="hotkey-input"
              />
              {getHotkeyConflict(editHotkey) && (
                <p className="text-hint text-bb-error-fg" data-testid="hotkey-conflict">
                  {getHotkeyConflict(editHotkey)}
                </p>
              )}
              <Toggle
                label={t('panels.machine.macros.toolbar')}
                checked={editToolbar}
                onChange={setEditToolbar}
                testId="toolbar-checkbox"
              />
              {editToolbar && (
                <div className="flex flex-wrap gap-1" role="group" aria-label={t('panels.machine.macros.icon', 'Toolbar icon')}>
                  {Object.entries(macroIcons).map(([name, Icon]) => (
                    <IconButton key={name} label={t('panels.machine.macros.icons.' + name, name)}
                      pressed={editIcon === name} icon={<Icon size={16} aria-hidden />}
                      onClick={() => setEditIcon(macroIconName(name))} />
                  ))}
                </div>
              )}
              <div className="flex flex-wrap gap-1.5 pb-1">
                <Button tone="primary" fill onClick={() => void handleSave()}>
                  {t('common.save')}
                </Button>
                <Button fill onClick={handleCancel}>
                  {t('common.cancel')}
                </Button>
              </div>
            </div>
          ) : (
            <>
              <IconButton
                size="xs"
                icon={<Play size={14} />}
                label={t('panels.machine.macros.run')}
                onClick={() => runMacro(macro.id)}
              />
              <div className="min-w-0 flex-1">
                <div className="flex items-center gap-1.5">
                  <span className="truncate font-medium text-bb-text">{macro.name}</span>
                  {macro.hotkey && (
                    <kbd className="ml-auto shrink-0 rounded-[4px] bg-bb-track px-1 font-mono text-hint text-bb-text-muted">
                      {macro.hotkey}
                    </kbd>
                  )}
                </div>
                {macro.description && (
                  <div className="truncate text-hint text-bb-text-muted">{macro.description}</div>
                )}
              </div>
              <IconButton
                size="xs"
                icon={<Pencil size={14} />}
                label={t('panels.machine.macros.edit')}
                onClick={() => handleEdit(macro)}
              />
              <IconButton
                size="xs"
                icon={<Trash2 size={14} />}
                label={t('panels.machine.macros.delete')}
                onClick={() => deleteMacro(macro.id)}
              />
            </>
          )}
        </div>
      ))}
      </div>
    </div>
  );
}
