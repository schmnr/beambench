import { useRef } from 'react';
import type { KeyboardEvent, ReactNode } from 'react';
import { Tooltip } from './Tooltip';

interface SegmentedControlProps<T extends string> {
  label: string;
  value: T;
  /**
   * `ariaLabel` names an option whose label is an icon; it also shows as the
   * option's tooltip unless `hint` provides more detail. `testId` sets the option's data-testid.
   */
  options: ReadonlyArray<{ value: T; label: ReactNode; ariaLabel?: string; hint?: string; testId?: string }>;
  onChange: (v: T) => void;
  disabled?: boolean;
  /** `sm`: a 22 px tall switch for a section heading row (the Transform mm | in). */
  size?: 'md' | 'sm';
}

export function SegmentedControl<T extends string>({
  label,
  value,
  options,
  onChange,
  disabled = false,
  size = 'md',
}: SegmentedControlProps<T>) {
  const refs = useRef<Array<HTMLButtonElement | null>>([]);

  const move = (from: number, delta: number) => {
    const next = (from + delta + options.length) % options.length;
    onChange(options[next].value);
    refs.current[next]?.focus();
  };

  // A key the control handles stops here, so window-level shortcuts (the canvas
  // arrow-key nudge) never also act on it. Other keys pass through untouched.
  const onKeyDown = (event: KeyboardEvent<HTMLButtonElement>, index: number) => {
    let target: number;
    switch (event.key) {
      case 'ArrowRight':
      case 'ArrowDown':
        target = index + 1;
        break;
      case 'ArrowLeft':
      case 'ArrowUp':
        target = index - 1;
        break;
      case 'Home':
        target = 0;
        break;
      case 'End':
        target = options.length - 1;
        break;
      default:
        return;
    }
    event.preventDefault();
    event.stopPropagation();
    move(target, 0);
  };

  const selectedIndex = Math.max(
    0,
    options.findIndex((o) => o.value === value),
  );

  return (
    <div
      role="radiogroup"
      aria-label={label}
      aria-disabled={disabled || undefined}
      className={`grid ${size === 'sm' ? 'h-[22px]' : 'h-bb-control'} auto-cols-[minmax(max-content,1fr)] grid-flow-col rounded-bb-control bg-bb-track p-0.5 shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))]`}
    >
      {options.map((option, index) => {
        const selected = option.value === value;
        const button = (
          <button
            key={option.value}
            ref={(el) => {
              refs.current[index] = el;
            }}
            type="button"
            role="radio"
            aria-checked={selected}
            aria-label={option.ariaLabel}
            aria-description={option.hint}
            data-testid={option.testId}
            disabled={disabled}
            tabIndex={index === selectedIndex ? 0 : -1}
            onClick={() => onChange(option.value)}
            onKeyDown={(e) => onKeyDown(e, index)}
            className={`grid place-items-center whitespace-nowrap rounded-[5px] ${size === 'sm' ? 'px-1.5 text-hint' : 'px-2 text-label'} transition-colors disabled:cursor-not-allowed disabled:text-bb-text-disabled ${
              selected
                ? 'bg-bb-raised font-semibold text-bb-text shadow-bb-raised'
                : 'text-bb-text-muted hover:bg-bb-raised/50 hover:text-bb-text active:brightness-95'
            }`}
          >
            {option.label}
          </button>
        );
        const tooltip = option.hint ?? option.ariaLabel;
        return tooltip
          ? <Tooltip key={option.value} label={tooltip}>{button}</Tooltip>
          : button;
      })}
    </div>
  );
}
