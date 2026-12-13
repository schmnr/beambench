import type { ReactNode } from 'react';
import { Slash } from '../../icons';
import { Tooltip } from './Tooltip';
import { CommandTooltip } from './CommandTooltip';

interface IconToggleButtonProps {
  active: boolean;
  label: string;
  icon: ReactNode;
  inactiveIcon?: ReactNode;
  onClick: () => void;
  testId?: string;
  /** Command whose keyboard shortcut is shown in the tooltip. */
  commandId?: string;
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
}: IconToggleButtonProps) {
  const button = (
    <button
      type="button"
      onClick={onClick}
      aria-label={label}
      aria-pressed={active}
      data-testid={testId}
      className={`flex h-7 w-7 shrink-0 items-center justify-center rounded-lg border outline-none transition-colors focus-visible:ring-1 focus-visible:ring-bb-accent ${
        active
          ? 'border-bb-accent bg-bb-accent text-bb-on-accent hover:border-bb-accent-hover hover:bg-bb-accent-hover'
          : 'border-bb-border bg-bb-bg text-bb-text-muted hover:border-bb-accent/40 hover:bg-bb-hover hover:text-bb-text'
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
