import { useTranslation } from 'react-i18next';
import { useMachineStore } from '../../stores/machineStore';
import { DialogButton } from '../shared/DialogPrimitives';

/**
 * The one notice for an Experimental galvo driver. Shown once per board,
 * before anything but its identity has been read. Accepting connects;
 * cancelling leaves the board untouched.
 */
export function GalvoFirstUseWarning() {
  const { t } = useTranslation();
  const prompt = useMachineStore((state) => state.galvoFirstUsePrompt);
  const loading = useMachineStore((state) => state.loading);
  const accept = useMachineStore((state) => state.acceptGalvoFirstUse);
  const dismiss = useMachineStore((state) => state.dismissGalvoFirstUse);
  if (!prompt) return null;

  return (
    <div
      role="alertdialog"
      aria-labelledby="galvo-first-use-title"
      aria-describedby="galvo-first-use-body"
      data-testid="galvo-first-use-warning"
      className="space-y-2 rounded-bb-control border border-bb-warning-border bg-bb-warning-bg p-3 text-label text-bb-warning-fg"
    >
      <div id="galvo-first-use-title" className="text-title">
        {t('galvo_first_use.title')}
      </div>
      <p id="galvo-first-use-body">{t('galvo_first_use.notice')}</p>
      <p>{t('galvo_first_use.once')}</p>
      <div className="flex flex-wrap gap-1">
        <DialogButton
          tone="primary"
          disabled={loading}
          onClick={() => void accept()}
          data-testid="galvo-first-use-accept"
        >
          {t('galvo_first_use.accept')}
        </DialogButton>
        <DialogButton disabled={loading} onClick={dismiss}>
          {t('common.cancel')}
        </DialogButton>
      </div>
    </div>
  );
}
