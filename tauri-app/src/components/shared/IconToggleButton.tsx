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
      className={`flex h-7 w-7 shrink-0 items-center justify-center rounded-bb-control transition-colors active:brightness-95 ${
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
