import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { LoaderCircle } from '../../icons';
import { useBusyStore } from '../../stores/busyStore';

/** Quick files finish before this, so the indicator never flickers for them. */
export const BUSY_INDICATOR_DELAY_MS = 200;

/**
 * A quiet pill above the status bar that says the app is opening, importing
 * or saving a file. It appears only when the work takes longer than a moment.
 */
export function BusyIndicator() {
  const { t } = useTranslation();
  const activity = useBusyStore((state) => state.activities[state.activities.length - 1]);
  const activityId = activity?.id;
  const [shownId, setShownId] = useState<number | null>(null);

  useEffect(() => {
    if (activityId === undefined) return undefined;
    const timer = window.setTimeout(() => setShownId(activityId), BUSY_INDICATOR_DELAY_MS);
    return () => window.clearTimeout(timer);
  }, [activityId]);

  if (!activity || shownId !== activity.id) return null;

  const name = activity.name;
  const message =
    activity.kind === 'opening'
      ? t('status.busy_opening', { name })
      : activity.kind === 'saving'
        ? t('status.busy_saving', { name })
        : name
          ? t('status.busy_importing', { name })
          : t('status.busy_importing_files');

  return (
    <div
      role="status"
      aria-live="polite"
      data-testid="busy-indicator"
      className="pointer-events-none fixed bottom-10 left-1/2 z-40 flex max-w-[80vw] -translate-x-1/2 items-center gap-2 rounded-bb-panel bg-bb-surface-elevated px-3 py-2 text-label text-bb-text shadow-bb-popover"
    >
      <LoaderCircle size={14} className="shrink-0 text-bb-accent motion-safe:animate-spin" />
      <span className="min-w-0 truncate">{message}</span>
    </div>
  );
}
