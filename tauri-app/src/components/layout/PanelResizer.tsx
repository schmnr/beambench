import { useCallback, useEffect, useRef, useState } from 'react';
import type { KeyboardEvent } from 'react';
import { useTranslation } from 'react-i18next';

interface PanelResizerProps {
  onResize: (delta: number) => void;
  direction: 'left' | 'right' | 'bottom';
  /** The dock's current size in px, reported as aria-valuenow. */
  size?: number;
  /** Smallest size the keyboard can reach, so arrows never collapse the dock (a drag still can). */
  minSize?: number;
  /** Largest size the keyboard can reach. */
  maxSize?: number;
}

/** How far one arrow key press resizes the dock. */
const KEYBOARD_STEP_PX = 16;

const LABEL_KEYS = {
  left: 'panels.dock.resize_left',
  right: 'panels.dock.resize_right',
  bottom: 'panels.dock.resize_bottom',
} as const;

export function PanelResizer({ onResize, direction, size, minSize, maxSize }: PanelResizerProps) {
  const { t } = useTranslation();
  const dragging = useRef(false);
  const lastPos = useRef(0);
  const [isDragging, setIsDragging] = useState(false);

  const isHorizontal = direction === 'bottom';

  const handleMouseDown = useCallback(
    (e: React.MouseEvent) => {
      e.preventDefault();
      dragging.current = true;
      setIsDragging(true);
      lastPos.current = isHorizontal ? e.clientY : e.clientX;
    },
    [isHorizontal],
  );

  useEffect(() => {
    const handleMouseMove = (e: MouseEvent) => {
      if (!dragging.current) return;
      if (isHorizontal) {
        const delta = e.clientY - lastPos.current;
        lastPos.current = e.clientY;
        onResize(-delta);
      } else {
        const delta = e.clientX - lastPos.current;
        lastPos.current = e.clientX;
        onResize(direction === 'left' ? delta : -delta);
      }
    };

    const handleMouseUp = (e: MouseEvent) => {
      if (!dragging.current) return;
      if ((isHorizontal ? e.clientY : e.clientX) !== lastPos.current) handleMouseMove(e);
      dragging.current = false;
      setIsDragging(false);
    };

    window.addEventListener('mousemove', handleMouseMove);
    window.addEventListener('mouseup', handleMouseUp);
    return () => {
      window.removeEventListener('mousemove', handleMouseMove);
      window.removeEventListener('mouseup', handleMouseUp);
    };
  }, [onResize, direction, isHorizontal]);

  // Arrow keys move the edge as a drag of 16 px would, so the same sign rules apply.
  const handleKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    let move = 0;
    if (isHorizontal) {
      if (e.key === 'ArrowUp') move = -KEYBOARD_STEP_PX;
      else if (e.key === 'ArrowDown') move = KEYBOARD_STEP_PX;
    } else if (e.key === 'ArrowLeft') move = -KEYBOARD_STEP_PX;
    else if (e.key === 'ArrowRight') move = KEYBOARD_STEP_PX;
    if (move === 0) return;
    e.preventDefault();
    e.stopPropagation();
    // How much the dock grows, as for a mouse drag.
    let grow = isHorizontal ? -move : direction === 'left' ? move : -move;
    if (size !== undefined) {
      const lowest = Math.min(size, minSize ?? size);
      const highest = Math.max(size, maxSize ?? size);
      grow = Math.max(lowest, Math.min(highest, size + grow)) - size;
    }
    if (grow !== 0) onResize(grow);
  };

  const active = isDragging;

  return (
    <div
      role="separator"
      aria-orientation={isHorizontal ? 'horizontal' : 'vertical'}
      aria-label={t(LABEL_KEYS[direction])}
      aria-valuenow={size}
      aria-valuemin={size !== undefined ? minSize : undefined}
      aria-valuemax={size !== undefined ? maxSize : undefined}
      tabIndex={0}
      onMouseDown={handleMouseDown}
      onKeyDown={handleKeyDown}
      data-dragging={active ? 'true' : undefined}
      className={`group flex flex-shrink-0 items-center justify-center ${
        isHorizontal ? 'h-1 cursor-row-resize' : 'w-1 cursor-col-resize'
      }`}
    >
      {/* A hairline that thickens on hover and while dragging; the 4 px hit area is unchanged. */}
      <div
        className={`transition-all ${
          isHorizontal
            ? `w-full ${active ? 'h-[3px] bg-bb-accent/60' : 'h-px bg-bb-border group-hover:h-[3px] group-hover:bg-bb-accent/60'}`
            : `h-full ${active ? 'w-[3px] bg-bb-accent/60' : 'w-px bg-bb-border group-hover:w-[3px] group-hover:bg-bb-accent/60'}`
        }`}
      />
    </div>
  );
}
