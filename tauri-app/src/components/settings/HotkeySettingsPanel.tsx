import { ToolButton } from '../shared/ToolButton';
import { useCallback, useEffect, useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import {
  getCommandMetadata,
  getEffectiveHotkey,
  hotkeyConflictsWithCommand,
  isReservedHotkey,
  type CommandMetadata,
  type CustomHotkeys,
} from '../../commands/commandRegistry';
import { hotkeyFromKeyboardEvent, normalizeHotkey } from '../../utils/hotkeyMatch';
import { useMacroStore } from '../../stores/macroStore';
import { RotateCcw, Search } from '../../icons';
import { Button } from '../shared/Button';
import { DialogButton, DialogNotice, DIALOG_TONE } from '../shared/DialogPrimitives';

/** A key binding drawn as a key chip (the text colour is added per column). */
const KEY_CHIP_CLASS =
  'inline-block h-5 max-w-full truncate rounded-bb-control bg-bb-surface-2 px-1.5 font-sans text-hint leading-5 shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))]';

const COLUMNS_CLASS = 'grid grid-cols-[minmax(180px,1fr)_120px_110px_132px] items-center gap-3';

interface HotkeySettingsPanelProps {
  value: CustomHotkeys;
  onChange: (value: CustomHotkeys) => void;
  disabled?: boolean;
}

export function HotkeySettingsPanel({ value, onChange, disabled = false }: HotkeySettingsPanelProps) {
  const { t } = useTranslation();
  const macros = useMacroStore((state) => state.macros);
  const [query, setQuery] = useState('');
  const [capturingId, setCapturingId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const translateCommandLabel = useCallback((command: CommandMetadata) => (
    command.labelKey ? t(command.labelKey, { defaultValue: command.label }) : command.label
  ), [t]);

  const translateCommandGroup = useCallback((command: CommandMetadata) => (
    command.groupKey ? t(command.groupKey, { defaultValue: command.group }) : command.group
  ), [t]);

  const commands = useMemo(() => {
    const q = query.trim().toLowerCase();
    return getCommandMetadata()
      .filter((command) => command.editable || command.defaultHotkey)
      .map((command) => ({
        ...command,
        displayLabel: translateCommandLabel(command),
        displayGroup: translateCommandGroup(command),
      }))
      .filter((command) => {
        if (!q) return true;
        return command.displayLabel.toLowerCase().includes(q)
          || command.displayGroup.toLowerCase().includes(q)
          || command.id.toLowerCase().includes(q)
          || (getEffectiveHotkey(command.id, value)?.toLowerCase().includes(q) ?? false);
      });
  }, [query, translateCommandGroup, translateCommandLabel, value]);

  useEffect(() => {
    if (!capturingId) return undefined;
    const onKeyDown = (event: KeyboardEvent) => {
      event.preventDefault();
      event.stopPropagation();
      const hotkey = hotkeyFromKeyboardEvent(event);
      if (!hotkey) {
        setError(t('dialog.hotkey_editor.error_incomplete'));
        return;
      }
      if (isReservedHotkey(hotkey)) {
        setError(t('dialog.hotkey_editor.error_reserved', { hotkey }));
        return;
      }
      const nextValue = { ...value, [capturingId]: hotkey };
      const commandConflict = hotkeyConflictsWithCommand(capturingId, hotkey, nextValue);
      if (commandConflict) {
        setError(t('dialog.hotkey_editor.error_command_conflict', {
          hotkey,
          command: translateCommandLabel(commandConflict),
        }));
        return;
      }
      const macroConflict = macros.find((macro) => normalizeHotkey(macro.hotkey) === hotkey);
      if (macroConflict) {
        setError(t('dialog.hotkey_editor.error_macro_conflict', { hotkey, macro: macroConflict.name }));
        return;
      }
      onChange(nextValue);
      setCapturingId(null);
      setError(null);
    };
    window.addEventListener('keydown', onKeyDown, true);
    return () => window.removeEventListener('keydown', onKeyDown, true);
  }, [capturingId, macros, onChange, t, translateCommandLabel, value]);

  const resetCommand = (commandId: string) => {
    const nextValue = { ...value };
    delete nextValue[commandId];
    onChange(nextValue);
    setError(null);
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3" data-testid="hotkey-settings-panel">
      <div className="flex gap-2">
        {/* The search field pattern of the connected library panels. */}
        <div className="flex h-bb-control min-w-0 flex-1 items-center gap-2 rounded-bb-control bg-bb-input px-2 shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))]">
          <Search size={16} className="shrink-0 text-bb-text-muted" aria-hidden />
          <input aria-label={t('dialog.hotkey_editor.search')}
            className="min-w-0 flex-1 bg-transparent text-label text-bb-text placeholder:text-bb-text-muted"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder={t('dialog.hotkey_editor.search')}
          />
        </div>
        <DialogButton
          disabled={disabled || Object.keys(value).length === 0}
          onClick={() => {
            onChange({});
            setCapturingId(null);
            setError(null);
          }}
        >
          {t('dialog.hotkey_editor.reset_all')}
        </DialogButton>
      </div>
      {error && (
        <DialogNotice tone={DIALOG_TONE.error} role="alert">
          {error}
        </DialogNotice>
      )}
      <div className={`${COLUMNS_CLASS} border-b border-bb-border px-3 pb-2 text-hint font-semibold text-bb-text-muted`}>
        <span>{t('dialog.hotkey_editor.function')}</span>
        <span>{t('dialog.hotkey_editor.current')}</span>
        <span>{t('dialog.hotkey_editor.default')}</span>
        <span className="text-right">{t('dialog.hotkey_editor.actions')}</span>
      </div>
      <div className="min-h-0 flex-1 overflow-auto rounded-bb-control border border-bb-border">
        {commands.map((command) => {
          const effectiveHotkey = getEffectiveHotkey(command.id, value);
          const defaultHotkey = normalizeHotkey(command.defaultHotkey);
          const overridden = Object.prototype.hasOwnProperty.call(value, command.id);
          const capturing = capturingId === command.id;
          return (
            <div
              key={command.id}
              className={`${COLUMNS_CLASS} border-b border-bb-border px-3 py-2 text-label last:border-b-0`}
            >
              <div className="min-w-0">
                <div className="truncate text-bb-text">{command.displayLabel}</div>
                <div className="truncate text-hint text-bb-text-muted">{command.displayGroup}</div>
              </div>
              <div className="flex min-w-0 items-center gap-1">
                {effectiveHotkey
                  ? <kbd className={`${KEY_CHIP_CLASS} text-bb-text`}>{effectiveHotkey}</kbd>
                  : <span className="truncate text-hint text-bb-text-muted">{t('dialog.hotkey_editor.none')}</span>}
                {overridden && <span className="shrink-0 text-hint text-bb-accent">{t('dialog.hotkey_editor.custom')}</span>}
              </div>
              <div className="flex min-w-0 items-center">
                {defaultHotkey
                  ? <kbd className={`${KEY_CHIP_CLASS} text-bb-text-muted`}>{defaultHotkey}</kbd>
                  : <span className="truncate text-hint text-bb-text-muted">{t('dialog.hotkey_editor.none')}</span>}
              </div>
              <div className="flex items-center justify-end gap-2">
                <Button
                  tone={capturing ? 'tint' : 'default'}
                  disabled={!command.editable || disabled}
                  onClick={() => {
                    setCapturingId(command.id);
                    setError(t('dialog.hotkey_editor.prompt', { command: command.displayLabel }));
                  }}
                >
                  {capturing ? t('dialog.hotkey_editor.press_keys') : t('dialog.hotkey_editor.assign')}
                </Button>
                <ToolButton label={t('dialog.hotkey_editor.reset')} icon={<RotateCcw size={16} aria-hidden />}
                  tone="quiet"
                  disabled={!command.editable || !overridden || disabled}
                  onClick={() => resetCommand(command.id)} />
              </div>
            </div>
          );
        })}
      </div>
    </div>
  );
}
