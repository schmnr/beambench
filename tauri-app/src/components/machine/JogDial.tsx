import { useEffect, useState, type PointerEvent, type ReactNode } from 'react';
import {
  ArrowDownLeft,
  ArrowDownRight,
  ArrowUpLeft,
  ArrowUpRight,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  ChevronUp,
  Crosshair,
} from '../../icons';
import { Tooltip } from '../shared/Tooltip';

/** The eight jog directions; the names match the `panels.machine.jog.*` label keys. */
export type JogDirection =
  | 'northwest'
  | 'up'
  | 'northeast'
  | 'left'
  | 'right'
  | 'southwest'
  | 'down'
  | 'southeast';

export interface JogDialRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

/** Side of the dial's square box, in px. */
export const JOG_DIAL_SIZE = 116;

/**
 * Hit areas inside the 116 px box. The single source for the buttons'
 * positions. Cardinals sit on the ring; diagonals sit on the box corners,
 * 24 px square so every target meets the 24 x 24 minimum.
 */
export const JOG_DIAL_RECTS: Record<JogDirection, JogDialRect> = {
  up: { x: 38, y: 8, w: 40, h: 33 },
  down: { x: 38, y: 75, w: 40, h: 33 },
  left: { x: 8, y: 41, w: 34, h: 34 },
  right: { x: 74, y: 41, w: 34, h: 34 },
  northwest: { x: 0, y: 0, w: 24, h: 24 },
  northeast: { x: 92, y: 0, w: 24, h: 24 },
  southwest: { x: 0, y: 92, w: 24, h: 24 },
  southeast: { x: 92, y: 92, w: 24, h: 24 },
};

export const JOG_CARDINALS: readonly JogDirection[] = ['up', 'down', 'left', 'right'];
export const JOG_DIAGONALS: readonly JogDirection[] = [
  'northwest',
  'northeast',
  'southwest',
  'southeast',
];

const ICONS: Record<JogDirection, ReactNode> = {
  up: <ChevronUp size={16} weight="fill" />,
  down: <ChevronDown size={16} weight="fill" />,
  left: <ChevronLeft size={16} weight="fill" />,
  right: <ChevronRight size={16} weight="fill" />,
  northwest: <ArrowUpLeft size={12} weight="bold" />,
  northeast: <ArrowUpRight size={12} weight="bold" />,
  southwest: <ArrowDownLeft size={12} weight="bold" />,
  southeast: <ArrowDownRight size={12} weight="bold" />,
};

const BUTTON_BASE =
  'absolute grid place-items-center transition-colors disabled:cursor-not-allowed disabled:text-bb-text-disabled';
const BUTTON_IDLE =
  'hover:bg-bb-accent/[0.14] hover:text-bb-accent focus-visible:bg-bb-accent/[0.14] focus-visible:text-bb-accent';
const BUTTON_PRESSED = 'bg-bb-accent text-bb-on-accent';
const CARDINAL = 'rounded-[8px] text-bb-text-soft disabled:hover:bg-transparent';
const DIAGONAL =
  'rounded-[6px] bg-bb-panel text-bb-text-muted shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))] disabled:hover:bg-bb-panel';

export interface JogDialProps {
  disabled: boolean;
  labels: Record<JogDirection, string>;
  onPressStart(dir: JogDirection, e: PointerEvent<HTMLButtonElement>): void;
  onPressEnd(dir: JogDirection, e: PointerEvent<HTMLButtonElement>): void;
  onPressCancel(dir: JogDirection, e: PointerEvent<HTMLButtonElement>): void;
}

/**
 * Round eight-way jog dial. It owns no jog logic: the press handlers are the
 * Move panel's own (tap = one step, hold = continuous, cancel stops). It only
 * keeps a pressed look from pointer down until pointer up, cancel or lost
 * capture, so a held continuous jog stays visibly pressed.
 */
export function JogDial({ disabled, labels, onPressStart, onPressEnd, onPressCancel }: JogDialProps) {
  const [pressed, setPressed] = useState<JogDirection | null>(null);

  // A release that never reaches the button (no pointer capture) still clears the look.
  useEffect(() => {
    if (pressed === null) return;
    const clear = () => setPressed(null);
    window.addEventListener('pointerup', clear);
    window.addEventListener('pointercancel', clear);
    window.addEventListener('blur', clear);
    return () => {
      window.removeEventListener('pointerup', clear);
      window.removeEventListener('pointercancel', clear);
      window.removeEventListener('blur', clear);
    };
  }, [pressed]);

  useEffect(() => {
    if (disabled) setPressed(null);
  }, [disabled]);

  const renderButton = (dir: JogDirection, diagonal: boolean) => {
    const rect = JOG_DIAL_RECTS[dir];
    const isPressed = pressed === dir;
    return (
      <Tooltip key={dir} label={labels[dir]}>
        <button
          type="button"
          aria-label={labels[dir]}
          disabled={disabled}
          data-pressed={isPressed || undefined}
          style={{ left: rect.x, top: rect.y, width: rect.w, height: rect.h }}
          className={`${BUTTON_BASE} ${diagonal ? DIAGONAL : CARDINAL} ${isPressed ? BUTTON_PRESSED : BUTTON_IDLE}`}
          onPointerDown={(event) => {
            setPressed(dir);
            onPressStart(dir, event);
          }}
          onPointerUp={(event) => {
            setPressed(null);
            onPressEnd(dir, event);
          }}
          onPointerCancel={(event) => {
            setPressed(null);
            onPressCancel(dir, event);
          }}
          onLostPointerCapture={(event) => {
            setPressed(null);
            onPressCancel(dir, event);
          }}
        >
          {ICONS[dir]}
        </button>
      </Tooltip>
    );
  };

  return (
    <div
      className="relative shrink-0"
      style={{ width: JOG_DIAL_SIZE, height: JOG_DIAL_SIZE }}
      data-testid="jog-dial"
    >
      <div
        aria-hidden="true"
        className="absolute inset-[6px] rounded-full bg-bb-surface-2 shadow-bb-raised ring-1 ring-inset ring-bb-button-border"
      />
      {JOG_CARDINALS.map((dir) => renderButton(dir, false))}
      {JOG_DIAGONALS.map((dir) => renderButton(dir, true))}
      <div
        aria-hidden="true"
        className="pointer-events-none absolute grid place-items-center rounded-full bg-bb-panel text-bb-text-muted shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))]"
        style={{ left: 41, top: 41, width: 34, height: 34 }}
      >
        <Crosshair size={16} weight="duotone" />
      </div>
    </div>
  );
}
