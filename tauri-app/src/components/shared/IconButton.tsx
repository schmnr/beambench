import { Tooltip } from './Tooltip';
import { CommandTooltip } from './CommandTooltip';

interface IconButtonProps {
  icon: React.ReactNode;
  label: string;
  onClick: (event?: React.MouseEvent<HTMLButtonElement>) => void;
  disabled?: boolean;
  active?: boolean;
  size?: 'xs' | 'sm' | 'md';
  /** Command whose keyboard shortcut is shown in the tooltip. */
  commandId?: string;
}

export function IconButton({ icon, label, onClick, disabled, active, size = 'md', commandId }: IconButtonProps) {
  const dim = size === 'xs' ? 'w-7 h-7' : size === 'sm' ? 'w-9 h-9' : 'w-10 h-10';
  const button = (
    <button
      onClick={disabled ? undefined : onClick}
      disabled={disabled}
      aria-label={label}
      // Disabled buttons get no mouse events, so fall back to the native title.
      title={disabled ? label : undefined}
      className={`${dim} flex items-center justify-center rounded-bb-control transition-colors ${
        active
          ? 'bg-bb-accent/15 text-bb-accent'
          : disabled
            ? 'text-bb-text-disabled cursor-default'
            : 'text-bb-text-soft hover:text-bb-text hover:bg-bb-hover active:brightness-95'
      }`}
    >
      {icon}
    </button>
  );
  return commandId
    ? <CommandTooltip label={label} commandId={commandId}>{button}</CommandTooltip>
    : <Tooltip label={label}>{button}</Tooltip>;
}
