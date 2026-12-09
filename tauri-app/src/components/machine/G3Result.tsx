import type { ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { useG3ResultsSlot } from './g3Ui';

/** One tool's output, shown in the shared Results list when there is one. */
export function G3Result({ title, children }: { title: string; children: ReactNode }) {
  const slot = useG3ResultsSlot();
  if (!slot) return <>{children}</>;
  return createPortal(
    <div className="space-y-0.5 border-l-2 border-bb-accent/60 pl-2">
      <p className="font-medium text-bb-text-muted">{title}</p>
      {children}
    </div>,
    slot,
  );
}
