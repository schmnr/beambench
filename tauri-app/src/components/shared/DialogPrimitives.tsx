import type { ButtonHTMLAttributes, ReactNode, Ref } from 'react';

export type DialogButtonTone = 'primary' | 'secondary' | 'danger' | 'quiet';
export const DIALOG_TONE = {
  primary: 'primary',
  secondary: 'secondary',
  danger: 'danger',
  quiet: 'quiet',
  info: 'info',
  warning: 'warning',
  error: 'error',
  success: 'success',
} as const;
export const DIALOG_TAB_ORIENTATION = {
  horizontal: 'horizontal',
  vertical: 'vertical',
} as const;

// Same tones as the standard Button.
const buttonToneClasses: Record<DialogButtonTone, string> = {
  primary:
    'bg-bb-accent text-bb-on-accent font-semibold shadow-bb-raised hover:bg-bb-accent-hover',
  secondary:
    'bg-bb-surface-2 text-bb-text shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))] hover:bg-bb-surface-3',
  danger:
    'bg-bb-surface-2 text-bb-error-fg shadow-[inset_0_0_0_1px_rgb(var(--bb-error)/0.55)] hover:bg-bb-error/10',
  quiet:
    'bg-transparent text-bb-text-soft hover:bg-bb-hover hover:text-bb-text',
};

export function DialogButton({
  tone = 'secondary',
  icon,
  className = '',
  children,
  type = 'button',
  ...props
}: ButtonHTMLAttributes<HTMLButtonElement> & {
  tone?: DialogButtonTone;
  icon?: ReactNode;
  /** Passed through to the button (React 19 hands a ref to a function component as a prop). */
  ref?: Ref<HTMLButtonElement>;
}) {
  return (
    <button
      type={type}
      className={`inline-flex h-bb-control items-center justify-center gap-1.5 whitespace-nowrap rounded-bb-control px-2.5 [&>svg]:shrink-0 text-label font-medium transition-colors active:translate-y-[0.5px] active:brightness-95 disabled:cursor-not-allowed disabled:opacity-45 ${buttonToneClasses[tone]} ${className}`}
      {...props}
    >
      {icon}
      {children}
    </button>
  );
}

export function DialogFooter({
  leading,
  children,
}: {
  leading?: ReactNode;
  children?: ReactNode;
}) {
  return (
    <div className="flex min-h-14 flex-wrap items-center justify-between gap-2 px-[18px] py-3">
      <div className="flex min-w-0 flex-wrap items-center gap-2">{leading}</div>
      <div className="flex flex-wrap items-center justify-end gap-2">{children}</div>
    </div>
  );
}

export function DialogSectionHeader({
  icon,
  title,
  description,
  actions,
}: {
  icon?: ReactNode;
  title: ReactNode;
  description?: ReactNode;
  actions?: ReactNode;
}) {
  return (
    <div className="flex min-h-10 items-center justify-between gap-3 border-b border-bb-border px-3 py-2">
      <div className="min-w-0">
        <div className="flex items-center gap-2 text-label font-medium text-bb-text-muted">
          {icon ? <span className="text-bb-accent">{icon}</span> : null}
          <span className="truncate">{title}</span>
        </div>
        {description ? (
          <div className="mt-1 max-w-2xl text-hint text-bb-text-muted">
            {description}
          </div>
        ) : null}
      </div>
      {actions ? <div className="flex shrink-0 items-center gap-1.5">{actions}</div> : null}
    </div>
  );
}

export function DialogSection({
  icon,
  title,
  description,
  actions,
  children,
  className = '',
}: {
  icon?: ReactNode;
  title: ReactNode;
  description?: ReactNode;
  actions?: ReactNode;
  children: ReactNode;
  className?: string;
}) {
  return (
    <section className={`overflow-hidden rounded-bb-panel bg-bb-panel shadow-bb-panel ${className}`}>
      <DialogSectionHeader icon={icon} title={title} description={description} actions={actions} />
      <div className="p-3">{children}</div>
    </section>
  );
}

export function DialogNotice({
  tone = 'info',
  icon,
  children,
  actions,
  testId,
  role = 'status',
}: {
  tone?: 'info' | 'warning' | 'error' | 'success';
  icon?: ReactNode;
  children: ReactNode;
  actions?: ReactNode;
  testId?: string;
  /** `none` leaves the notice out of the live regions: a result summary that sits next to its own status output. */
  role?: 'status' | 'alert' | 'none';
}) {
  const toneClass = {
    info: 'border-bb-accent/30 bg-bb-accent/8 text-bb-text-muted',
    warning: 'border-bb-warning-border bg-bb-warning-bg text-bb-warning-fg',
    error: 'border-bb-error-border bg-bb-error-bg text-bb-error-fg',
    success: 'border-bb-success-border bg-bb-success-bg text-bb-success-fg',
  }[tone];

  return (
    <div
      role={role === 'none' ? undefined : role}
      data-testid={testId}
      className={`flex items-start justify-between gap-3 rounded-bb-control border px-3 py-2 text-xs leading-5 ${toneClass}`}
    >
      <div className="flex min-w-0 items-start gap-2">
        {icon ? <span className="mt-0.5 shrink-0">{icon}</span> : null}
        <div className="min-w-0">{children}</div>
      </div>
      {actions ? <div className="flex shrink-0 flex-wrap items-center justify-end gap-1.5">{actions}</div> : null}
    </div>
  );
}

export function DialogTabs<T extends string>({
  tabs,
  activeTab,
  onChange,
  orientation = 'horizontal',
  testId = 'tab-bar',
  idPrefix,
}: {
  tabs: ReadonlyArray<{ id: T; label: ReactNode; icon?: ReactNode }>;
  activeTab: T;
  onChange: (tab: T) => void;
  orientation?: 'horizontal' | 'vertical';
  testId?: string;
  /**
   * Gives each tab the id `${idPrefix}-tab-${id}` and points it at the panel
   * `${idPrefix}-panel`, so the panel can take its name from the active tab.
   */
  idPrefix?: string;
}) {
  const vertical = orientation === 'vertical';
  return (
    <div
      role="tablist"
      aria-orientation={orientation}
      data-testid={testId}
      className={
        vertical
          ? 'flex w-full flex-col gap-1 p-2'
          : 'flex min-h-10 items-center gap-0.5 overflow-x-auto border-b border-bb-border px-3.5 py-1.5'
      }
    >
      {tabs.map((tab) => {
        const active = tab.id === activeTab;
        return (
          <button
            key={tab.id}
            type="button"
            role="tab"
            id={idPrefix ? `${idPrefix}-tab-${tab.id}` : undefined}
            aria-controls={idPrefix ? `${idPrefix}-panel` : undefined}
            aria-selected={active}
            data-testid={`tab-${tab.id}`}
            onClick={() => onChange(tab.id)}
            className={`group flex items-center gap-2 rounded-[6px] text-label font-medium transition-colors ${
              vertical ? 'min-h-8 w-full px-3 py-1.5 text-left' : 'h-7 shrink-0 px-2.5'
            } ${
              active
                ? 'bg-bb-surface-2 text-bb-text shadow-[inset_0_0_0_1px_rgb(var(--bb-button-border))]'
                : 'text-bb-text-muted hover:bg-bb-hover hover:text-bb-text'
            }`}
          >
            {tab.icon ? (
              <span className={active ? 'shrink-0 text-bb-accent' : 'shrink-0 text-bb-text-dim group-hover:text-bb-text-muted'}>
                {tab.icon}
              </span>
            ) : null}
            <span className={vertical ? 'min-w-0 break-words' : 'truncate'}>{tab.label}</span>
          </button>
        );
      })}
    </div>
  );
}

export const dialogControlClassName =
  'h-bb-control rounded-bb-control border border-bb-control-border bg-bb-input px-2 text-label text-bb-text transition-colors hover:border-bb-text-muted disabled:cursor-not-allowed disabled:opacity-50';
