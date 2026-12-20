import type { ReactNode } from 'react';
import { Button, type ButtonProps } from './Button';
import { CommandTooltip } from './CommandTooltip';
import { Tooltip } from './Tooltip';

type ToolButtonProps = Omit<ButtonProps, 'size' | 'children' | 'fill' | 'wrap' | 'centered' | 'className'> & {
  label: string;
  icon: ReactNode;
  commandId?: string;
  hint?: string;
};

/** Outlined toolbar action. Share the same height as adjacent fields.
 * The wrapper receives pointer events even when the control is disabled. */
export function ToolButton({ label, hint, commandId, icon, ...props }: ToolButtonProps) {
  const explainDisabled = props.disabled && hint && hint !== label;
  const control = (
    <span className="inline-flex shrink-0 items-center"
      tabIndex={explainDisabled ? 0 : undefined}
      role={explainDisabled ? 'group' : undefined} aria-label={explainDisabled ? label : undefined}>
      <Button aria-description={hint && hint !== label ? hint : undefined} {...props} aria-label={label} icon={icon}
        className="w-bb-control !px-0 disabled:pointer-events-none" />
    </span>
  );
  return commandId
    ? <CommandTooltip label={hint ?? label} commandId={commandId}>{control}</CommandTooltip>
    : <Tooltip label={hint ?? label}>{control}</Tooltip>;
}
