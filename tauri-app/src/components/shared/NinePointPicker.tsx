import { useRef } from 'react';
import type { KeyboardEvent } from 'react';
import { Tooltip } from './Tooltip';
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

export interface NinePointPickerProps {
  value: AnchorPoint;
  onChange: (value: AnchorPoint) => void;
  disabled?: boolean;
  labels: { group: string; anchors: Record<AnchorPoint, string> };
  /**
   * `boxed` (default): 24 px cells on a recessed track, a larger dot for the
   * selected anchor (the Run mode Job Origin). `compact`: the Transform header's
   * bare 3 x 3 grid of 6 px dots, the selected one in accent (mockup `.anchor`).
   */
  size?: 'boxed' | 'compact';
}

const GROUP_CLASS = {
  boxed: 'grid shrink-0 grid-cols-[repeat(3,24px)] gap-0.5 rounded-bb-control bg-bb-track p-1 shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))]',
  compact: 'grid shrink-0 grid-cols-[repeat(3,10px)] grid-rows-[repeat(3,10px)]',
} as const;

const CELL_CLASS = {
  boxed: 'grid h-6 w-6 place-items-center rounded-[5px] transition-colors hover:bg-bb-hover disabled:cursor-not-allowed disabled:hover:bg-transparent',
  compact: 'group grid h-[10px] w-[10px] place-items-center disabled:cursor-not-allowed',
} as const;

function dotClass(size: 'boxed' | 'compact', checked: boolean): string {
  if (size === 'compact') {
    return checked
      ? 'h-1.5 w-1.5 rounded-full bg-bb-accent'
      : 'h-1.5 w-1.5 rounded-full bg-bb-text-dim transition-colors group-hover:bg-bb-text-muted group-disabled:group-hover:bg-bb-text-dim';
  }
  return checked
    ? 'h-2.5 w-2.5 rounded-full bg-bb-accent'
    : 'h-1 w-1 rounded-full bg-bb-text-dim';
}

/**
 * A 3 x 3 grid of dots for picking one of nine anchors, as a radio group with
 * one tab stop. Arrow keys move within the grid and stop at its edges.
 */
export function NinePointPicker({ value, onChange, disabled = false, labels, size = 'boxed' }: NinePointPickerProps) {
  const refs = useRef<Array<HTMLButtonElement | null>>([]);
  const checkedIndex = GRID.indexOf(value);
  const tabIndexAt = checkedIndex >= 0 ? checkedIndex : 0;

  const onKeyDown = (event: KeyboardEvent<HTMLButtonElement>, index: number) => {
    const step = STEP[event.key];
    if (!step) return;
    // A handled arrow stays here, even at an edge, so it never nudges the canvas selection.
    event.preventDefault();
    event.stopPropagation();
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
      className={`${GROUP_CLASS[size]} ${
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
              className={CELL_CLASS[size]}
            >
              <span
                aria-hidden="true"
                className={dotClass(size, checked)}
              />
            </button>
          </Tooltip>
        );
      })}
    </div>
  );
}
