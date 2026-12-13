import type { ReactNode } from 'react';

interface PartProps {
  title?: ReactNode;
  actions?: ReactNode;
  children: ReactNode;
  className?: string;
}

export function Panel({ title, actions, children, className }: PartProps) {
  return (
    <section
      className={`flex min-h-0 flex-col overflow-hidden rounded-bb-panel bg-bb-panel shadow-bb-panel ${className ?? ''}`}
    >
      {title !== undefined || actions ? (
        <header className="flex items-center gap-2 px-3.5 pt-2.5 text-title text-bb-text">
          {title !== undefined ? <h3 className="min-w-0 flex-1 text-title">{title}</h3> : <span className="flex-1" />}
          {actions}
        </header>
      ) : null}
      {children}
    </section>
  );
}

export function Section({ title, actions, children, className }: PartProps) {
  return (
    <div
      className={`flex flex-col gap-[7px] px-3.5 py-[9px] [&+&]:shadow-[inset_0_1px_0_rgb(var(--bb-border))] ${className ?? ''}`}
    >
      {title !== undefined || actions ? (
        <div className="flex min-h-[18px] flex-wrap items-center justify-between gap-x-2 gap-y-0.5">
          {title !== undefined ? (
            <h4 className="m-0 text-label font-medium text-bb-text-muted">{title}</h4>
          ) : null}
          {actions}
        </div>
      ) : null}
      {children}
    </div>
  );
}
