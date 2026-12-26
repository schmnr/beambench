import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { DialogButton, DialogFooter, DIALOG_TONE } from '../shared/DialogPrimitives';
import { useProjectStore } from '../../stores/projectStore';
import { useUnsavedGuardStore } from '../../stores/unsavedGuardStore';

/**
 * Save / Don't Save / Cancel prompt shown before any action that would
 * discard unsaved project changes (quit, New, Open). The pending action is
 * parked in unsavedGuardStore and runs after a save or an explicit discard.
 */
export function UnsavedChangesDialog() {
  const { t } = useTranslation();
  const pendingAction = useUnsavedGuardStore((s) => s.pendingAction);
  const clear = useUnsavedGuardStore((s) => s.clear);
  const [busy, setBusy] = useState(false);

  if (!pendingAction) return null;

  const handleCancel = () => {
    if (busy) return;
    pendingAction.cancel?.();
    clear();
  };

  const handleDiscard = () => {
    if (busy) return;
    const { execute } = pendingAction;
    clear();
    void execute();
  };

  const handleSave = async () => {
    if (busy) return;
    setBusy(true);
    try {
      await useProjectStore.getState().saveProject();
      // Save As can be cancelled, in which case the project stays dirty and
      // the user keeps the dialog (their pending action must not run).
      const stillDirty = useProjectStore.getState().project?.dirty ?? false;
      if (stillDirty) return;
      const { execute } = pendingAction;
      clear();
      await execute();
    } finally {
      setBusy(false);
    }
  };

  return (
    <MovableResizableDialogFrame
      title={t('dialog.unsaved_changes.title')}
      titleId="unsaved-changes-title"
      agentControls={{ apply: busy ? undefined : handleSave }}
      testId="unsaved-changes-dialog"
      rememberFrame={false}
      initialWidth={400}
      initialHeight={190}
      minWidth={340}
      minHeight={160}
      onRequestClose={handleCancel}
      closeDisabled={busy}
      footer={(
        <DialogFooter
          leading={(
            <DialogButton
              data-testid="unsaved-changes-discard"
              data-discard-project
              onClick={handleDiscard}
              disabled={busy}
            >
              {t('dialog.unsaved_changes.discard')}
            </DialogButton>
          )}
        >
          <DialogButton
            tone={DIALOG_TONE.secondary}
            data-testid="unsaved-changes-cancel"
            onClick={handleCancel}
            disabled={busy}
          >
            {t('common.cancel')}
          </DialogButton>
          <DialogButton
            tone={DIALOG_TONE.primary}
            data-testid="unsaved-changes-save"
            onClick={() => { void handleSave(); }}
            disabled={busy}
          >
            {t('common.save')}
          </DialogButton>
        </DialogFooter>
      )}
    >
      <div className="min-h-0 flex-1 overflow-y-auto px-[18px] py-4 text-label text-bb-text">
        <p>{t('dialog.unsaved_changes.message')}</p>
      </div>
    </MovableResizableDialogFrame>
  );
}
