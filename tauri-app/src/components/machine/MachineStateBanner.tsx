import type { ReactNode } from 'react';

export type MachineStateBannerTone = 'alarm' | 'neutral' | 'paused';

/** Background, edge and text of each banner tone, for blocks that share the banner look. */
export const MACHINE_STATE_BANNER_TONE_CLASS: Record<MachineStateBannerTone, string> = {
  alarm: 'bg-bb-error-bg shadow-[inset_0_0_0_1px_rgb(var(--bb-error-border))] text-bb-error-fg',
  paused: 'bg-bb-warning-bg shadow-[inset_0_0_0_1px_rgb(var(--bb-warning-border))] text-bb-warning-fg',
  neutral: 'bg-bb-surface-2 shadow-[inset_0_0_0_1px_rgb(var(--bb-border))] text-bb-text-muted',
};

interface MachineStateBannerProps {
  tone: MachineStateBannerTone;
  icon: ReactNode;
  title: string;
  children?: ReactNode;
  testId?: string;
}

/** A state notice at the top of a machine panel: icon, bold title, then a hint. */
export function MachineStateBanner({ tone, icon, title, children, testId }: MachineStateBannerProps) {
  return (
    <div
      role={tone === 'alarm' ? 'alert' : 'status'}
      className={`flex items-start gap-2 rounded-[8px] px-2.5 py-2 text-label ${MACHINE_STATE_BANNER_TONE_CLASS[tone]}`}
      data-testid={testId}
    >
      <span className="mt-px flex shrink-0 items-center" aria-hidden="true">{icon}</span>
      <span className="min-w-0">
        <span className="font-semibold">{title}</span>
        {children ? <> {children}</> : null}
      </span>
    </div>
  );
}
