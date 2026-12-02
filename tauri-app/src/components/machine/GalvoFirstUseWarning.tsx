import { useTranslation } from 'react-i18next';
import { useMachineStore } from '../../stores/machineStore';

/** Matches the backend's limit for the first mark on a board. */
export const GALVO_FIRST_MARK_POWER_CAP_PERCENT = 30;

/**
 * Shown once per galvo board, before anything but its identity has been
 * read. Accepting connects; cancelling leaves the board untouched.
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
      className="space-y-2 rounded border border-bb-warning-border bg-bb-warning-bg p-3 text-xs text-bb-warning-fg"
    >
      <div id="galvo-first-use-title" className="text-sm font-semibold">
        {t('galvo_first_use.title')}
      </div>
      <ul id="galvo-first-use-body" className="list-disc space-y-1 pl-4">
        <li>{t('galvo_first_use.untested')}</li>
        <li>{t('galvo_first_use.eyewear')}</li>
        <li>{t('galvo_first_use.stop')}</li>
        <li>{t('galvo_first_use.dry_run')}</li>
        <li>
          {t('galvo_first_use.power_cap', { percent: GALVO_FIRST_MARK_POWER_CAP_PERCENT })}
        </li>
      </ul>
      <p>{t('galvo_first_use.once')}</p>
      <div className="flex flex-wrap gap-1">
        <button
          type="button"
          className="rounded bg-bb-accent px-2 py-1 text-xs text-bb-on-accent hover:bg-bb-accent-hover disabled:opacity-60"
          disabled={loading}
          onClick={() => void accept()}
          data-testid="galvo-first-use-accept"
        >
          {t('galvo_first_use.accept')}
        </button>
        <button
          type="button"
          className="rounded border border-bb-border bg-bb-bg px-2 py-1 text-xs text-bb-text hover:bg-bb-hover disabled:opacity-60"
          disabled={loading}
          onClick={dismiss}
        >
          {t('common.cancel')}
        </button>
      </div>
    </div>
  );
}
