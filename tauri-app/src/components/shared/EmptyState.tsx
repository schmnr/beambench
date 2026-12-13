import type { ReactNode } from 'react';

interface EmptyStateProps {
  icon?: ReactNode;
  title: string;
  hint?: string;
  action?: ReactNode;
}

export function EmptyState({ icon, title, hint, action }: EmptyStateProps) {
  return (
    <div className="flex flex-col items-center gap-1.5 rounded-[9px] border border-dashed border-bb-control-border px-3.5 py-4 text-center text-label text-bb-text-muted">
      {icon ? <span aria-hidden="true" className="text-bb-text-dim">{icon}</span> : null}
      <strong className="font-medium text-bb-text-soft">{title}</strong>
      {hint ? <span>{hint}</span> : null}
      {action}
    </div>
  );
}
