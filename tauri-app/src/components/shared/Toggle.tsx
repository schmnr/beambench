import { useLayoutEffect, useRef } from 'react';

interface ToggleProps {
  label?: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
  disabled?: boolean;
  className?: string;
  /** Kept for call-site compatibility; label-first is now the default layout. */
  labelFirst?: boolean;
  /** Test id for the checkbox input. */
  testId?: string;
  /** Id of the element that describes the checkbox (aria-describedby). */
  describedBy?: string;
  /** Mixed state (some of a selection on, some off): drawn as a dash and exposed as mixed. */
  indeterminate?: boolean;
  /** Draws the pill of ToggleSwitch and says switch to screen readers. */
  asSwitch?: boolean;
}

const CHECKBOX_LOOK =
  'h-[15px] w-[15px] rounded-[4px] bg-bb-input shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))] indeterminate:bg-bb-accent indeterminate:shadow-none';
const SWITCH_LOOK =
  'h-4 w-7 rounded-full bg-bb-track shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))] checked:hover:bg-bb-accent-hover';

/**
 * Checkbox row: label on the left, control on the right — the panel-row
 * convention everywhere. (The old default centered the pair, which left
 * checkboxes floating mid-panel.)
 */
export function Toggle({
  label,
  checked,
  onChange,
  disabled,
  className = '',
  testId,
  describedBy,
  indeterminate = false,
  asSwitch = false,
}: ToggleProps) {
  const inputRef = useRef<HTMLInputElement>(null);
  // `indeterminate` is a DOM property only. A click clears it natively, so it is set
  // again after every render.
  useLayoutEffect(() => {
    if (inputRef.current) inputRef.current.indeterminate = indeterminate;
  });
  return (
    <label
      className={`flex min-h-8 items-center justify-between gap-3 text-label ${
        disabled ? 'cursor-not-allowed' : 'cursor-pointer'
      } ${className}`}
    >
      {label ? <span className="text-bb-text-muted">{label}</span> : <span />}
      {/* A real checkbox drawn as a custom box; the tick is drawn on top. */}
      <span className="relative inline-flex shrink-0">
        <input
          ref={inputRef}
          type="checkbox"
          role={asSwitch ? 'switch' : undefined}
          data-testid={testId}
          aria-describedby={describedBy}
          checked={checked}
          onChange={(e) => onChange(e.target.checked)}
          disabled={disabled}
          className={`peer m-0 cursor-[inherit] appearance-none transition-colors checked:bg-bb-accent checked:shadow-none disabled:opacity-50 ${
            asSwitch ? SWITCH_LOOK : CHECKBOX_LOOK
          }`}
        />
        {asSwitch ? (
          <span
            aria-hidden="true"
            className="pointer-events-none absolute left-[3px] top-[3px] h-2.5 w-2.5 rounded-full bg-bb-text-muted transition-transform peer-checked:translate-x-3 peer-checked:bg-bb-on-accent peer-disabled:opacity-50"
          />
        ) : (
          <>
            <span
              aria-hidden="true"
              className="pointer-events-none absolute left-[3.5px] top-[4px] hidden h-[4px] w-[8px] -rotate-45 border-b-2 border-l-2 border-bb-on-accent peer-checked:block peer-indeterminate:hidden peer-disabled:opacity-50"
            />
            <span
              aria-hidden="true"
              className="pointer-events-none absolute left-[3.5px] top-[6.5px] hidden h-[2px] w-[8px] rounded-full bg-bb-on-accent peer-indeterminate:block peer-disabled:opacity-50"
            />
          </>
        )}
      </span>
    </label>
  );
}
