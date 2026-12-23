import type { ButtonHTMLAttributes, ReactNode, Ref } from 'react';

export type ButtonTone = 'default' | 'primary' | 'tint' | 'quiet' | 'danger' | 'caution' | 'cautionSolid';

export interface ButtonProps extends Omit<ButtonHTMLAttributes<HTMLButtonElement>, 'className'> {
  tone?: ButtonTone;
  /** compact = control height; hero = 38px tall with 14px text (Start). */
  size?: 'compact' | 'hero';
  icon?: ReactNode;
  /** Sets aria-busy, disables the button and shows a spinner in place of the icon. */
  busy?: boolean;
  /** Grows to share a row; never shrinks below its text. */
  fill?: boolean;
  /** Center a standalone action at its natural width, even in a column that stretches children. */
  centered?: boolean;
  /**
   * Lets a long label wrap onto more lines and the button grow taller, for
   * labels that can be wider than a narrow card. A short label looks the same.
   */
  wrap?: boolean;
  className?: string;
  /** The button element, for a trigger that places a popover by its own position. */
  ref?: Ref<HTMLButtonElement>;
}

const TONES: Record<ButtonTone, string> = {
  default:
    'bg-bb-surface-2 text-bb-text shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))] hover:bg-bb-surface-3',
  primary:
    'bg-bb-accent text-bb-on-accent font-semibold shadow-bb-raised hover:bg-bb-accent-hover',
  tint:
    'bg-bb-accent/[0.14] text-bb-accent font-semibold shadow-[inset_0_0_0_1px_rgb(var(--bb-accent)/0.45)] hover:bg-bb-accent/20',
  quiet: 'bg-transparent text-bb-text-soft hover:bg-bb-hover hover:text-bb-text',
  danger:
    'bg-bb-surface-2 text-bb-error-fg shadow-[inset_0_0_0_1px_rgb(var(--bb-error)/0.55)] hover:bg-bb-error/10',
  /** Amber: held or cautionary actions such as Hold to Fire and Resume. */
  caution:
    'bg-bb-surface-2 text-bb-warning shadow-[inset_0_0_0_1px_rgb(var(--bb-warning)/0.55)] hover:bg-bb-warning/10',
  /** Solid amber: the one amber main action, Resume in place of Start. */
  cautionSolid:
    'bg-bb-warning text-bb-on-warning font-semibold shadow-bb-raised hover:bg-bb-warning-hover',
};

/**
 * A disabled outlined tone keeps a recessed fill and a quiet inset edge, so it keeps
 * its shape: the surface colour equals the panel colour in both themes.
 */
const DISABLED =
  'disabled:bg-bb-track/50 disabled:text-bb-text-disabled disabled:shadow-[inset_0_0_0_1px_rgb(var(--bb-border))]';
/** A quiet button has no shape when enabled, so it has none when disabled either. */
const DISABLED_QUIET = 'disabled:bg-bb-surface disabled:text-bb-text-disabled disabled:shadow-none';
/**
 * A disabled main action (Start while a job runs) keeps a recessed fill and the
 * control edge, so it stays in place in both themes without looking clickable.
 */
const DISABLED_PRIMARY =
  'disabled:bg-bb-track disabled:text-bb-text-soft disabled:shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))]';

/** The spinner a busy button shows in place of its icon. */
export function ButtonSpinner({ className = '' }: { className?: string }) {
  return (
    <span
      aria-hidden="true"
      data-testid="button-spinner"
      className={`inline-block h-3.5 w-3.5 shrink-0 animate-spin rounded-full border-2 border-current border-t-transparent motion-reduce:animate-none ${className}`.trimEnd()}
    />
  );
}

export function Button({
  tone = 'default',
  size = 'compact',
  icon,
  busy = false,
  fill = false,
  centered = false,
  wrap = false,
  className,
  children,
  disabled,
  type = 'button',
  ...rest
}: ButtonProps) {
  const sizeClass =
    size === 'hero'
      ? 'h-[38px] px-4 text-[14px] gap-2 rounded-[9px] font-semibold'
      : wrap
        ? 'min-h-bb-control py-1 px-2.5 text-label gap-1.5 rounded-bb-control'
        : 'h-bb-control px-2.5 text-label gap-1.5 rounded-bb-control';
  const classes = [
    `${centered ? 'mx-auto flex w-fit max-w-full' : 'inline-flex'} items-center justify-center [&>svg]:shrink-0 ${wrap ? 'whitespace-normal text-center' : 'whitespace-nowrap'} font-medium select-none`,
    'transition-colors active:translate-y-[0.5px] active:brightness-95',
    'disabled:active:translate-y-0 disabled:active:brightness-100',
    tone === 'primary' ? DISABLED_PRIMARY : tone === 'quiet' ? DISABLED_QUIET : DISABLED,
    busy ? 'cursor-progress disabled:cursor-progress' : 'disabled:cursor-not-allowed',
    sizeClass,
    TONES[tone],
    fill ? (wrap ? 'flex-auto min-w-0' : 'flex-auto min-w-max') : wrap ? 'min-w-0' : 'shrink-0',
    className ?? '',
  ]
    .filter(Boolean)
    .join(' ');

  return (
    <button
      type={type}
      {...rest}
      disabled={disabled || busy}
      aria-busy={busy || undefined}
      className={classes}
    >
      {busy ? (
        <ButtonSpinner />
      ) : (
        icon
      )}
      {children}
    </button>
  );
}
