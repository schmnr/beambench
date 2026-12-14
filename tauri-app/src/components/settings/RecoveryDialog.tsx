import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import type { RecoveryInfo } from '../../services/persistenceService';
import { Button } from '../shared/Button';
import { DialogButton, DialogFooter, DIALOG_TONE } from '../shared/DialogPrimitives';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';

interface RecoveryDialogProps {
  recoveries: RecoveryInfo[];
  onRestore: (path: string) => void;
  onDiscard: (path: string) => void;
  onDiscardAll: () => void;
  onClose: () => void;
}

/** As wide as the old dialog (400 px); tall enough for a few files, then the list scrolls. */
const INITIAL_WIDTH = 400;
const MIN_WIDTH = 340;
const MIN_HEIGHT = 220;
const BASE_HEIGHT = 210;
const ROW_HEIGHT = 40;
const MAX_INITIAL_HEIGHT = 460;

export function RecoveryDialog({
  recoveries,
  onRestore,
  onDiscard,
  onDiscardAll,
  onClose,
}: RecoveryDialogProps) {
  const { t } = useTranslation();
  const initialHeight = Math.min(MAX_INITIAL_HEIGHT, BASE_HEIGHT + recoveries.length * ROW_HEIGHT);

  return createPortal(
    <MovableResizableDialogFrame
      title={t('dialog.recovery.title')}
      titleId="recovery-dialog-title"
      testId="recovery-dialog"
      initialWidth={INITIAL_WIDTH}
      initialHeight={initialHeight}
      minWidth={MIN_WIDTH}
      minHeight={MIN_HEIGHT}
      onRequestClose={onClose}
      closeOnBackdropClick
      // Shown at startup above the other dialogs, as it always was.
      zIndexClassName="z-[9999]"
      footer={(
        <DialogFooter
          leading={(
            <DialogButton onClick={onDiscardAll}>
              {t('dialog.recovery.discard_all')}
            </DialogButton>
          )}
        >
          <DialogButton tone={DIALOG_TONE.secondary} onClick={onClose}>
            {t('common.close')}
          </DialogButton>
        </DialogFooter>
      )}
    >
      <div className="min-h-0 flex-1 overflow-y-auto px-[18px] py-3">
        <p className="mb-3 text-label text-bb-text-muted">
          {t('dialog.recovery.description')}
        </p>
        <ul className="flex flex-col gap-2">
          {recoveries.map((r) => (
            <li
              key={r.path}
              className="flex items-center justify-between gap-2 rounded-bb-control bg-bb-surface px-2 py-1.5"
            >
              <span className="min-w-0 truncate text-label text-bb-text">
                {r.project_name}
              </span>
              <div className="flex shrink-0 gap-1">
                <Button tone="tint" onClick={() => onRestore(r.path)}>
                  {t('dialog.recovery.restore')}
                </Button>
                <Button tone="quiet" onClick={() => onDiscard(r.path)}>
                  {t('dialog.recovery.discard')}
                </Button>
              </div>
            </li>
          ))}
        </ul>
      </div>
    </MovableResizableDialogFrame>,
    document.body,
  );
}
