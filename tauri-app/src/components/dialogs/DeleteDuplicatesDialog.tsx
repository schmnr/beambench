import { useTranslation } from 'react-i18next';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { DialogButton, DialogFooter, DIALOG_TONE } from '../shared/DialogPrimitives';

interface DeleteDuplicatesDialogProps {
  duplicateCount: number;
  onCancel: () => void;
  onConfirm: () => void;
}

export function DeleteDuplicatesDialog({
  duplicateCount,
  onCancel,
  onConfirm,
}: DeleteDuplicatesDialogProps) {
  const { t } = useTranslation();
  const hasDuplicates = duplicateCount > 0;

  return (
    <MovableResizableDialogFrame
      agentControls={{ state: { duplicateCount }, apply: hasDuplicates ? onConfirm : undefined }}
      title={t('dialog.delete_duplicates.title')}
      titleId="delete-duplicates-title"
      testId="delete-duplicates-dialog"
      rememberFrame={false}
      initialWidth={360}
      initialHeight={190}
      minWidth={320}
      minHeight={170}
      onRequestClose={onCancel}
      footer={(
        <DialogFooter>
          {hasDuplicates ? (
            <>
              <DialogButton tone={DIALOG_TONE.secondary} onClick={onCancel}>
                {t('common.cancel')}
              </DialogButton>
              <DialogButton
                tone={DIALOG_TONE.primary}
                data-testid="delete-duplicates-confirm"
                onClick={onConfirm}
              >
                {t('dialog.delete_duplicates.delete_button', { count: duplicateCount })}
              </DialogButton>
            </>
          ) : (
            <DialogButton
              tone={DIALOG_TONE.secondary}
              data-testid="delete-duplicates-ok"
              onClick={onCancel}
            >
              {t('common.ok')}
            </DialogButton>
          )}
        </DialogFooter>
      )}
    >
      <div className="min-h-0 flex-1 overflow-y-auto px-[18px] py-4 text-label text-bb-text">
        {hasDuplicates ? (
          <p>{t('dialog.delete_duplicates.detected', { count: duplicateCount })}</p>
        ) : (
          <p>{t('dialog.delete_duplicates.none_detected')}</p>
        )}
      </div>
    </MovableResizableDialogFrame>
  );
}
