import { useRef, useCallback, useEffect } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import { Import, X } from '../../icons';
import { IconButton } from '../shared/IconButton';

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
  const dragRef = useRef<{ startX: number; startY: number; panelX: number; panelY: number } | null>(null);
  const resizeRef = useRef<{ startX: number; startY: number; startW: number; startH: number } | null>(null);
  const dragCleanupRef = useRef<(() => void) | null>(null);
  const resizeCleanupRef = useRef<(() => void) | null>(null);

  // Cleanup document listeners on unmount to prevent leaks
  useEffect(() => {
    return () => {
      dragCleanupRef.current?.();
      resizeCleanupRef.current?.();
    };
  }, []);

  // Title bar drag
  const handleTitleMouseDown = useCallback(
    (e: React.MouseEvent) => {
      if (e.button !== 0) return; // left-click only — prevent right-click drag
      // Ignore clicks on buttons
      if ((e.target as HTMLElement).closest('button')) return;
      e.preventDefault();
      onFocus();
      dragRef.current = { startX: e.clientX, startY: e.clientY, panelX: x, panelY: y };

      const handleMouseMove = (me: MouseEvent) => {
        if (!dragRef.current) return;
        const dx = me.clientX - dragRef.current.startX;
        const dy = me.clientY - dragRef.current.startY;
        const newX = Math.max(0, Math.min(window.innerWidth - 100, dragRef.current.panelX + dx));
        const newY = Math.max(0, Math.min(window.innerHeight - 40, dragRef.current.panelY + dy));
        onMove(newX, newY);
      };

      const handleMouseUp = () => {
        dragRef.current = null;
        dragCleanupRef.current = null;
        document.removeEventListener('mousemove', handleMouseMove);
        document.removeEventListener('mouseup', handleMouseUp);
      };

      document.addEventListener('mousemove', handleMouseMove);
      document.addEventListener('mouseup', handleMouseUp);
      dragCleanupRef.current = () => {
        document.removeEventListener('mousemove', handleMouseMove);
        document.removeEventListener('mouseup', handleMouseUp);
      };
    },
    [x, y, onMove, onFocus],
  );

  // Resize handle
  const handleResizeMouseDown = useCallback(
    (e: React.MouseEvent, axis: 'both' | 'x' | 'y' = 'both') => {
      e.preventDefault();
      e.stopPropagation();
      onFocus();
      resizeRef.current = { startX: e.clientX, startY: e.clientY, startW: width, startH: height };

      const handleMouseMove = (me: MouseEvent) => {
        if (!resizeRef.current) return;
        const dx = me.clientX - resizeRef.current.startX;
        const dy = me.clientY - resizeRef.current.startY;
        onResize(
          axis === 'y' ? resizeRef.current.startW : Math.max(minWidth, resizeRef.current.startW + dx),
          axis === 'x' ? resizeRef.current.startH : Math.max(minHeight, resizeRef.current.startH + dy),
        );
      };

      const handleMouseUp = () => {
        resizeRef.current = null;
        resizeCleanupRef.current = null;
        document.removeEventListener('mousemove', handleMouseMove);
        document.removeEventListener('mouseup', handleMouseUp);
      };

      document.addEventListener('mousemove', handleMouseMove);
      document.addEventListener('mouseup', handleMouseUp);
      resizeCleanupRef.current = () => {
        document.removeEventListener('mousemove', handleMouseMove);
        document.removeEventListener('mouseup', handleMouseUp);
      };
    },
    [width, height, minWidth, minHeight, onResize, onFocus],
  );

  return createPortal(
    <div
      data-testid={`floating-panel-${panelId}`}
      className="fixed flex flex-col overflow-hidden rounded-bb-panel bg-bb-surface-elevated shadow-bb-popover"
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
      <div className="flex-1 min-h-0 overflow-hidden">{children}</div>

      {/* Resize from the right edge, the bottom edge or the corner */}
      <div
        className="absolute bottom-5 right-0 top-9 w-1.5 cursor-ew-resize"
        data-testid={`floating-panel-${panelId}-resize-right`}
        onMouseDown={(e) => handleResizeMouseDown(e, 'x')}
      />
      <div
        className="absolute bottom-0 left-0 right-5 h-1.5 cursor-ns-resize"
        data-testid={`floating-panel-${panelId}-resize-bottom`}
        onMouseDown={(e) => handleResizeMouseDown(e, 'y')}
      />
      <div
        className="absolute bottom-0 right-0 h-5 w-5 cursor-nwse-resize"
        data-testid={`floating-panel-${panelId}-resize-handle`}
        onMouseDown={(e) => handleResizeMouseDown(e, 'both')}
      >
        <div className="absolute bottom-1 right-1 h-2.5 w-2.5 border-b border-r border-bb-text-dim" />
      </div>
    </div>,
    document.body,
  );
}
