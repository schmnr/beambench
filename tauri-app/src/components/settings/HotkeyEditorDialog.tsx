import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { wrapBackendError } from '../../i18n/errors';
import { bindHotkey, editableCommands } from '../../commands/dialogHotkeys';
import type { CustomHotkeys } from '../../commands/commandRegistry';
import { useAppStore } from '../../stores/appStore';
import { useNotificationStore } from '../../stores/notificationStore';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { HotkeySettingsPanel } from './HotkeySettingsPanel';
import { DialogButton, DialogFooter, DIALOG_TONE } from '../shared/DialogPrimitives';

interface HotkeyEditorDialogProps {
  onClose: () => void;
}

export function HotkeyEditorDialog({ onClose }: HotkeyEditorDialogProps) {
  const { t } = useTranslation();
  const settings = useAppStore((state) => state.settings);
  const updateSettings = useAppStore((state) => state.updateSettings);
  const push = useNotificationStore((state) => state.push);
  const [draft, setDraft] = useState<CustomHotkeys>(settings?.custom_hotkeys ?? {});
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    setDraft(settings?.custom_hotkeys ?? {});
  }, [settings?.custom_hotkeys]);

  const save = async () => {
    setBusy(true);
    try {
      await updateSettings({ custom_hotkeys: draft });
      push(t('dialog.hotkey_editor.saved'), 'success');
      onClose();
    } catch (saveError) {
      push(wrapBackendError(String(saveError)), 'error');
    } finally {
      setBusy(false);
    }
  };

  return (
    <MovableResizableDialogFrame
      agentControls={{
        state: { draft, busy }, editable: busy ? [] : editableCommands.map(c => c.id),
        change: busy ? undefined : (key, value) => setDraft(bindHotkey(draft, key, value)),
        actions: { reset_all: busy ? undefined : () => setDraft({}) },
        apply: busy ? undefined : save,
      }}
      title={t('dialog.hotkey_editor.title')}
      titleId="hotkey-editor-title"
      testId="hotkey-editor-dialog"
      initialWidth={820}
      initialHeight={650}
      minWidth={700}
      minHeight={460}
      onRequestClose={onClose}
      closeDisabled={busy}
      closeOnBackdropClick
      footer={(
        <DialogFooter>
          <DialogButton tone={DIALOG_TONE.secondary} onClick={onClose} disabled={busy}>
            {t('common.cancel')}
          </DialogButton>
          <DialogButton tone={DIALOG_TONE.primary} onClick={() => { void save(); }} disabled={busy}>
            {busy ? t('dialog.hotkey_editor.saving') : t('common.save')}
          </DialogButton>
        </DialogFooter>
      )}
    >
      <div className="flex min-h-0 flex-1 px-[18px] py-3">
        <HotkeySettingsPanel value={draft} onChange={setDraft} disabled={busy} />
      </div>
    </MovableResizableDialogFrame>
  );
}
