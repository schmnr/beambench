import type { ReactNode } from 'react';
import { useTranslation } from 'react-i18next';

/** The frame shape choice as a panel row: its name on the left, the shapes on the right. */
export function FrameShapeRow({ testId, children }: { testId: string; children: ReactNode }) {
  const { t } = useTranslation();
  return (
    <div className="flex min-h-8 flex-wrap items-center justify-between gap-x-3 gap-y-1 text-label">
      <span className="text-bb-text-muted">{t('panels.machine.laser.frame_shape_label')}</span>
      <div data-testid={testId} className="shrink-0">{children}</div>
    </div>
  );
}
