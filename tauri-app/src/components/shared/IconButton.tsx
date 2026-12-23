import { ButtonSpinner } from './Button';
import { Tooltip } from './Tooltip';
import { CommandTooltip } from './CommandTooltip';

export type IconButtonSize = 'xs' | 'sm' | 'md' | 'rail' | 'header';

interface IconButtonProps {
  icon: React.ReactNode;
  label: string;
  onClick: (event?: React.MouseEvent<HTMLButtonElement>) => void;
  disabled?: boolean;
  active?: boolean;
  /** Toggle state, reported through aria-pressed and drawn as active. Omit for plain actions. */
  pressed?: boolean;
  /**
   * `rail`: the Design tool rail button (mockup `.rail span`, 36 x 34, 8 px radius).
   * `header`: a panel header icon (mockup `.icons span`, 24 x 24, 6 px radius).
   */
  size?: IconButtonSize;
  /** Shows a spinner in place of the icon and ignores clicks. Keeps the tooltip and the focus. */
  busy?: boolean;
  /** Test id for the button. */
  testId?: string;
  /** Command whose keyboard shortcut is shown in the tooltip. */
  commandId?: string;
}

const DIM: Record<IconButtonSize, string> = {
  xs: 'w-7 h-7 rounded-bb-control',
  sm: 'w-9 h-9 rounded-bb-control',
  md: 'w-10 h-10 rounded-bb-control',
  rail: 'w-9 h-[34px] rounded-[8px]',
  header: 'w-6 h-6 rounded-[6px]',
};

/** Mockup `--accent-soft`: 0.14 in dark, 0.10 in light (theme variant as in Tooltip). */
const RAIL_ACTIVE = "bg-bb-accent/[0.14] text-bb-accent [html[data-theme='light']_&]:bg-bb-accent/10";

/** Classes for an icon button, shared with other rail triggers so they look the same. */
export function iconButtonClass(size: IconButtonSize, active: boolean, disabled: boolean): string {
  const state = active
    ? size === 'rail' ? RAIL_ACTIVE : 'bg-bb-accent/15 text-bb-accent'
    : disabled
      ? 'text-bb-text-disabled cursor-default'
      : 'text-bb-text-soft hover:text-bb-text hover:bg-bb-hover active:brightness-95';
  return `${DIM[size]} inline-flex shrink-0 items-center justify-center transition-colors ${state}`;
}

export function IconButton({ icon, label, onClick, disabled, active, pressed, busy = false, size = 'md', commandId, testId }: IconButtonProps) {
  const button = (
    <button
      type="button"
      onClick={disabled || busy ? undefined : onClick}
      disabled={disabled}
      aria-busy={busy || undefined}
      aria-disabled={busy || undefined}
      aria-label={label}
      aria-pressed={pressed}
      data-testid={testId}
      // Disabled buttons get no mouse events, so fall back to the native title.
      title={disabled ? label : undefined}
      className={`${iconButtonClass(size, Boolean(active ?? pressed), Boolean(disabled))}${busy ? ' cursor-progress' : ''}`}
    >
      {busy ? <ButtonSpinner className="text-bb-accent" /> : icon}
    </button>
  );
  return commandId
    ? <CommandTooltip label={label} commandId={commandId}>{button}</CommandTooltip>
    : <Tooltip label={label}>{button}</Tooltip>;
}
