import { useRef, useCallback, useEffect } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import { Import, X } from '../../icons';
import { IconButton } from '../shared/IconButton';
import { ResizeEdges } from '../shared/ResizeEdges';
import { resizeFrame, type ResizeEdge } from '../../utils/windowFrame';

interface FloatingPanelProps {
  panelId: string;
  title: string;
  x: number;
  y: number;
  width: number;
  height: number;
  zIndex: number;
  minWidth?: number;
  minHeight?: number;
  children: React.ReactNode;
  onClose: () => void;
  onDock: () => void;
  onMove: (x: number, y: number) => void;
  onResize: (w: number, h: number) => void;
  onFocus: () => void;
  onTitleContextMenu?: (e: React.MouseEvent) => void;
}

// Apply the release too, without repeating the last resize or moving on a click.
function trackPanelDrag(start: React.MouseEvent, apply: (dx: number, dy: number) => void) {
  const { clientX, clientY } = start;
  let lastX = clientX;
  let lastY = clientY;
  function move(event: MouseEvent) {
    if (event.clientX === lastX && event.clientY === lastY) return;
    lastX = event.clientX;
    lastY = event.clientY;
    apply(lastX - clientX, lastY - clientY);
  }
  function stop() {
    document.removeEventListener('mousemove', move);
    document.removeEventListener('mouseup', release);
  }
  function release(event: MouseEvent) {
    stop();
    move(event);
  }
  document.addEventListener('mousemove', move);
  document.addEventListener('mouseup', release);
  return stop;
}

export function FloatingPanel({
  panelId,
  title,
  x,
  y,
  width,
  height,
  zIndex,
  minWidth = 200,
  minHeight = 150,
  children,
  onClose,
  onDock,
  onMove,
  onResize,
  onFocus,
  onTitleContextMenu,
}: FloatingPanelProps) {
  const { t } = useTranslation();
  const stopDrag = useRef<(() => void) | null>(null);
  useEffect(() => () => stopDrag.current?.(), []);

  // Title bar drag
  const handleTitleMouseDown = useCallback(
    (e: React.MouseEvent) => {
      if (e.button !== 0) return; // left-click only — prevent right-click drag
      // Ignore clicks on buttons
      if ((e.target as HTMLElement).closest('button')) return;
      e.preventDefault();
      onFocus();
      stopDrag.current?.();
      stopDrag.current = trackPanelDrag(e, (dx, dy) => {
        const newX = Math.max(0, Math.min(window.innerWidth - 100, x + dx));
        const newY = Math.max(0, Math.min(window.innerHeight - 40, y + dy));
        onMove(newX, newY);
      });
    },
    [x, y, onMove, onFocus],
  );

  // Resize from any side or corner
  const handleResizeStart = useCallback(
    (edge: ResizeEdge, e: React.MouseEvent) => {
      onFocus();
      const start = { left: x, top: y, width, height };
      stopDrag.current?.();
      stopDrag.current = trackPanelDrag(e, (dx, dy) => {
        const next = resizeFrame(start, edge, dx, dy, { width: minWidth, height: minHeight });
        if (edge.includes('n') || edge.includes('w')) onMove(next.left, next.top);
        onResize(next.width, next.height);
      });
    },
    [x, y, width, height, minWidth, minHeight, onMove, onResize, onFocus],
  );

  return createPortal(
    <div
      data-testid={`floating-panel-${panelId}`}
      className="fixed flex flex-col rounded-bb-panel bg-bb-surface-elevated shadow-bb-popover"
      style={{ left: x, top: y, width, height, zIndex: 30 + zIndex }}
      onMouseDown={onFocus}
      onContextMenu={(e) => e.preventDefault()}
    >
      {/* Title bar */}
      <div
        className="flex h-9 shrink-0 cursor-move select-none items-center gap-0.5 border-b border-bb-border pl-3 pr-1"
        onMouseDown={handleTitleMouseDown}
        onContextMenu={(e) => {
          e.preventDefault();
          e.stopPropagation();
          onTitleContextMenu?.(e);
        }}
      >
        <span className="min-w-0 flex-1 truncate text-title text-bb-text">{title}</span>
        <IconButton icon={<Import size={16} />} label={t('panels.floating.dock_tooltip')} onClick={onDock} size="xs" />
        <IconButton icon={<X size={16} />} label={t('panels.floating.close_tooltip')} onClick={onClose} size="xs" />
      </div>

      {/* Content */}
      <div className="min-h-0 flex-1 overflow-hidden rounded-b-bb-panel">{children}</div>

      <ResizeEdges testId={`floating-panel-${panelId}`} onResizeStart={handleResizeStart} />
    </div>,
    document.body,
  );
}
