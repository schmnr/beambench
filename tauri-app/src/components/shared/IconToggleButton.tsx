import type { MouseEvent, ReactNode } from 'react';
import { Slash } from '../../icons';
import { Tooltip } from './Tooltip';
import { CommandTooltip } from './CommandTooltip';

interface IconToggleButtonProps {
  active: boolean;
  label: string;
  icon: ReactNode;
  inactiveIcon?: ReactNode;
  onClick: (event: MouseEvent<HTMLButtonElement>) => void;
  testId?: string;
  /**
   * `row`: a 22 px quiet toggle for dense list and tree rows (the Outliner's eye
   * and lock): no fill until pressed, then the soft accent tint.
   */
  size?: 'md' | 'row';
  /**
   * Set false for a toggle whose label already names the next action
   * ("Show X" / "Hide X"): aria-pressed is then left out so it is not read as
   * "Show X, pressed". The active look stays.
   */
  announcePressed?: boolean;
  /** Command whose keyboard shortcut is shown in the tooltip. */
  commandId?: string;
}

/** Mockup `--accent-soft`: 0.14 in dark, 0.10 in light (as the shared context menu). */
const ACCENT_SOFT = "bg-bb-accent/[0.14] [html[data-theme='light']_&]:bg-bb-accent/10";

function rowClass(active: boolean): string {
  const base = 'flex h-[22px] w-[22px] shrink-0 items-center justify-center rounded-[6px] transition-colors';
  return active
    ? `${base} ${ACCENT_SOFT} text-bb-accent`
    : `${base} bg-transparent text-bb-text-muted hover:bg-bb-hover hover:text-bb-text`;
}

/** Compact icon-first boolean control used by dense inspector rows. */
export function IconToggleButton({
  active,
  label,
  icon,
  inactiveIcon,
  onClick,
  testId,
  commandId,
  size = 'md',
  announcePressed = true,
}: IconToggleButtonProps) {
  const button = (
    <button
      type="button"
      onClick={onClick}
      aria-label={label}
      aria-pressed={announcePressed ? active : undefined}
      data-testid={testId}
      className={size === 'row' ? rowClass(active) : `flex h-7 w-7 shrink-0 items-center justify-center rounded-bb-control transition-colors active:brightness-95 ${
        active
          ? 'bg-bb-accent/15 text-bb-accent shadow-[inset_0_0_0_1px_rgb(var(--bb-accent)/0.45)] hover:bg-bb-accent/20'
          : 'bg-bb-surface-2 text-bb-text-muted shadow-[inset_0_0_0_1px_rgb(var(--bb-button-border))] hover:bg-bb-surface-3 hover:text-bb-text'
      }`}
    >
      {active ? icon : (inactiveIcon ?? (
        <span className="relative inline-flex">
          {icon}
          <Slash size={18} className="absolute -left-px -top-px" aria-hidden={true} />
        </span>
      ))}
    </button>
  );
  return commandId
    ? <CommandTooltip label={label} commandId={commandId}>{button}</CommandTooltip>
    : <Tooltip label={label}>{button}</Tooltip>;
}
