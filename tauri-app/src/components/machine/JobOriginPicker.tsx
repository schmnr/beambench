import { useRef } from 'react';
import type { KeyboardEvent } from 'react';
import { Tooltip } from '../shared/Tooltip';
import type { AnchorPoint } from '../../types/project';

/** The nine anchors, row by row from the top left. */
const GRID: AnchorPoint[] = [
  'top_left', 'top_center', 'top_right',
  'center_left', 'center', 'center_right',
  'bottom_left', 'bottom_center', 'bottom_right',
];

const STEP: Record<string, { row: number; col: number }> = {
  ArrowUp: { row: -1, col: 0 },
  ArrowDown: { row: 1, col: 0 },
  ArrowLeft: { row: 0, col: -1 },
  ArrowRight: { row: 0, col: 1 },
};

interface JobOriginPickerProps {
  value: AnchorPoint;
  onChange: (value: AnchorPoint) => void;
  disabled?: boolean;
  labels: { group: string; anchors: Record<AnchorPoint, string> };
}

/**
 * A 3 x 3 grid of dots for the anchor the job is placed by. The selected
 * anchor shows a larger accent dot. Arrow keys move within the grid and stop
 * at its edges.
 */
export function JobOriginPicker({ value, onChange, disabled = false, labels }: JobOriginPickerProps) {
  const refs = useRef<Array<HTMLButtonElement | null>>([]);
  const checkedIndex = GRID.indexOf(value);
  const tabIndexAt = checkedIndex >= 0 ? checkedIndex : 0;

  const onKeyDown = (event: KeyboardEvent<HTMLButtonElement>, index: number) => {
    const step = STEP[event.key];
    if (!step) return;
    event.preventDefault();
    const row = Math.floor(index / 3) + step.row;
    const col = (index % 3) + step.col;
    if (row < 0 || row > 2 || col < 0 || col > 2) return;
    const next = row * 3 + col;
    onChange(GRID[next]);
    refs.current[next]?.focus();
  };

  return (
    <div
      role="radiogroup"
      aria-label={labels.group}
      aria-disabled={disabled || undefined}
      className={`grid shrink-0 grid-cols-[repeat(3,24px)] gap-0.5 rounded-bb-control bg-bb-track p-1 shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))] ${
        disabled ? 'opacity-50' : ''
      }`}
    >
      {GRID.map((anchor, index) => {
        const checked = anchor === value;
        return (
          <Tooltip key={anchor} label={labels.anchors[anchor]}>
            <button
              ref={(el) => {
                refs.current[index] = el;
              }}
              type="button"
              role="radio"
              aria-checked={checked}
              aria-label={labels.anchors[anchor]}
              disabled={disabled}
              tabIndex={index === tabIndexAt ? 0 : -1}
              onClick={() => onChange(anchor)}
              onKeyDown={(e) => onKeyDown(e, index)}
              className="grid h-6 w-6 place-items-center rounded-[5px] transition-colors hover:bg-bb-hover disabled:cursor-not-allowed disabled:hover:bg-transparent"
            >
              <span
                aria-hidden="true"
                className={
                  checked
                    ? 'h-2.5 w-2.5 rounded-full bg-bb-accent'
                    : 'h-1 w-1 rounded-full bg-bb-text-dim'
                }
              />
            </button>
          </Tooltip>
        );
      })}
    </div>
  );
}
