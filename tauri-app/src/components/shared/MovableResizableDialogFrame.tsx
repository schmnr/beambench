import {
  type MouseEvent as ReactMouseEvent,
  type ReactNode,
  useEffect,
  useRef,
  useState,
} from 'react';
import { useFocusTrap } from '../../hooks/useFocusTrap';

interface DialogFrame {
  left: number;
  top: number;
  width: number;
  height: number;
}

interface MovableResizableDialogFrameProps {
  title: string;
  titleId: string;
  testId?: string;
  /** Test id for the backdrop; defaults to `<testId>-backdrop`. */
  backdropTestId?: string;
  initialWidth: number;
  initialHeight: number;
  /**
   * Let the dialog be only as tall as its content, up to initialHeight, until
   * the user resizes it. For a wizard whose steps differ a lot in length.
   */
  fitContent?: boolean;
  minWidth: number;
  minHeight: number;
  onRequestClose?: () => void;
  closeOnBackdropClick?: boolean;
  /**
   * Whether Escape calls onRequestClose. Default true. Off for a dialog that
   * closes from its backdrop and buttons only. An Escape pressed inside the
   * dialog still stops there; with focus on the page body it is not handled.
   */
  closeOnEscape?: boolean;
  zIndexClassName?: string;
  backdropClassName?: string;
  headerActions?: ReactNode;
  children: ReactNode;
  /**
   * The bar under the body. Leave it out for a dialog whose actions sit in its
   * body (a wizard step); null still draws the empty bar.
   */
  footer?: ReactNode;
  /**
   * Picks the element to focus when the frame opens, in place of the backdrop.
   * Called once on open with the dialog element (role "dialog"), after the body
   * and footer are in the page, so it can return a ref's element or query the
   * dialog. Returning nothing keeps the default: the backdrop is focused, so
   * Escape works at once.
   */
  initialFocus?: (dialog: HTMLElement) => HTMLElement | null | undefined;
}

function clamp(value: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, value));
}

function initialFrame(
  width: number,
  height: number,
  minWidth: number,
  minHeight: number,
): DialogFrame {
  const viewportWidth = typeof window === 'undefined' ? width + 64 : window.innerWidth;
  const viewportHeight = typeof window === 'undefined' ? height + 64 : window.innerHeight;
  const safeWidth = clamp(width, minWidth, Math.max(minWidth, viewportWidth - 32));
  const safeHeight = clamp(height, minHeight, Math.max(minHeight, viewportHeight - 32));
  return {
    left: Math.max(16, Math.round((viewportWidth - safeWidth) / 2)),
    top: Math.max(16, Math.round((viewportHeight - safeHeight) / 2)),
    width: safeWidth,
    height: safeHeight,
  };
}

export function MovableResizableDialogFrame({
  title,
  titleId,
  testId,
  backdropTestId,
  initialWidth,
  initialHeight,
  fitContent = false,
  minWidth,
  minHeight,
  onRequestClose,
  closeOnBackdropClick = false,
  closeOnEscape = true,
  zIndexClassName = 'z-[9700]',
  backdropClassName = 'bg-black/20',
  headerActions,
  children,
  footer,
  initialFocus,
}: MovableResizableDialogFrameProps) {
  const [frame, setFrame] = useState(() =>
    initialFrame(initialWidth, initialHeight, minWidth, minHeight),
  );
  const [userSized, setUserSized] = useState(false);
  const fitting = fitContent && !userSized;
  const backdropRef = useRef<HTMLDivElement>(null);
  const dragRef = useRef<{ startX: number; startY: number; left: number; top: number } | null>(
    null,
  );
  const resizeRef = useRef<{
    startX: number;
    startY: number;
    width: number;
    height: number;
  } | null>(null);

  const dialogRef = useRef<HTMLElement>(null);

  useEffect(() => {
    const dialog = dialogRef.current;
    const target = initialFocus && dialog ? initialFocus(dialog) : null;
    (target ?? backdropRef.current)?.focus();
    // Only on open.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    if (!onRequestClose || !closeOnEscape) return;
    const handleDocumentKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Escape' || event.defaultPrevented) return;
      const dialogFrames = document.querySelectorAll<HTMLElement>('[data-bb-dialog-frame]');
      if (dialogFrames.item(dialogFrames.length - 1) !== backdropRef.current) return;
      event.preventDefault();
      event.stopPropagation();
      onRequestClose();
    };
    // A control can disappear while focused (for example, when cancelling an
    // inline name field), which moves focus to <body>. Keep Escape owned by the
    // active dialog even when the key event can no longer bubble from inside it.
    document.addEventListener('keydown', handleDocumentKeyDown);
    return () => document.removeEventListener('keydown', handleDocumentKeyDown);
  }, [onRequestClose, closeOnEscape]);

  // Runs after the initial-focus effect above, so the backdrop (or the
  // initialFocus element) keeps focus while Tab cycling stays inside the dialog.
  useFocusTrap(backdropRef, true);

  useEffect(() => {
    const handleMouseMove = (event: MouseEvent) => {
      const dragState = dragRef.current;
      if (dragState) {
        const dx = event.clientX - dragState.startX;
        const dy = event.clientY - dragState.startY;
        setFrame((current) => ({
          ...current,
          left: clamp(dragState.left + dx, 0, Math.max(0, window.innerWidth - 80)),
          top: clamp(dragState.top + dy, 0, Math.max(0, window.innerHeight - 40)),
        }));
      }
      const resizeState = resizeRef.current;
      if (resizeState) {
        const dx = event.clientX - resizeState.startX;
        const dy = event.clientY - resizeState.startY;
        setFrame((current) => {
          const width = clamp(
            resizeState.width + dx,
            minWidth,
            Math.max(minWidth, window.innerWidth - current.left),
          );
          const height = clamp(
            resizeState.height + dy,
            minHeight,
            Math.max(minHeight, window.innerHeight - current.top),
          );
          return { ...current, width, height };
        });
      }
    };
    const handleMouseUp = () => {
      dragRef.current = null;
      resizeRef.current = null;
    };
    const handleWindowResize = () => {
      setFrame((current) => ({
        left: clamp(current.left, 0, Math.max(0, window.innerWidth - 80)),
        top: clamp(current.top, 0, Math.max(0, window.innerHeight - 40)),
        width: clamp(current.width, minWidth, Math.max(minWidth, window.innerWidth - current.left)),
        height: clamp(
          current.height,
          minHeight,
          Math.max(minHeight, window.innerHeight - current.top),
        ),
      }));
    };
    document.addEventListener('mousemove', handleMouseMove);
    document.addEventListener('mouseup', handleMouseUp);
    window.addEventListener('resize', handleWindowResize);
    return () => {
      document.removeEventListener('mousemove', handleMouseMove);
      document.removeEventListener('mouseup', handleMouseUp);
      window.removeEventListener('resize', handleWindowResize);
    };
  }, [minHeight, minWidth]);

  const startDrag = (event: ReactMouseEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    event.preventDefault();
    dragRef.current = {
      startX: event.clientX,
      startY: event.clientY,
      left: frame.left,
      top: frame.top,
    };
  };

  const startResize = (event: ReactMouseEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    event.preventDefault();
    event.stopPropagation();
    // A content-sized dialog starts its resize from the height it has on screen.
    const height = fitting ? (dialogRef.current?.offsetHeight || frame.height) : frame.height;
    if (fitting) {
      setUserSized(true);
      setFrame((current) => ({ ...current, height }));
    }
    resizeRef.current = {
      startX: event.clientX,
      startY: event.clientY,
      width: frame.width,
      height,
    };
  };

  return (
    <div
      ref={backdropRef}
      className={`fixed inset-0 ${zIndexClassName} ${backdropClassName}`}
      data-testid={backdropTestId ?? (testId ? `${testId}-backdrop` : undefined)}
      data-bb-dialog-frame
      tabIndex={-1}
      onWheel={(event) => event.stopPropagation()}
      onClick={(event) => {
        if (closeOnBackdropClick && event.target === event.currentTarget) {
          onRequestClose?.();
        }
      }}
      onKeyDown={(event) => {
        if (event.key === 'Escape') {
          event.preventDefault();
          event.stopPropagation();
          if (closeOnEscape) onRequestClose?.();
          return;
        }
        // Plain keys pressed in a dialog stay in it, so Delete or an arrow never
        // reaches the canvas shortcuts behind it. Chords with Ctrl, Cmd or Alt
        // pass (save, undo). A plain Space passes too: the trace dialog pans and
        // the preview window plays with a window-level Space listener. F1 passes
        // so Quick Help still opens.
        if (event.ctrlKey || event.metaKey || event.altKey) return;
        if (event.key === ' ' || event.key === 'F1') return;
        event.stopPropagation();
      }}
    >
      <section
        ref={dialogRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        data-testid={testId}
        className="bb-comfortable absolute flex min-h-0 flex-col overflow-hidden rounded-[14px] bg-bb-panel shadow-bb-popover"
        style={{
          left: frame.left,
          top: frame.top,
          width: frame.width,
          ...(fitting ? { maxHeight: frame.height } : { height: frame.height }),
        }}
      >
        <div
          className="relative flex min-h-12 cursor-move select-none items-center justify-between gap-3 border-b border-bb-border px-[18px] py-3"
          data-testid={testId ? `${testId}-drag-handle` : undefined}
          onMouseDown={startDrag}
        >
          <h2 id={titleId} className="text-[15px] font-semibold text-bb-text">
            {title}
          </h2>
          {headerActions && (
            <div
              className="flex items-center gap-2"
              onMouseDown={(event) => event.stopPropagation()}
            >
              {headerActions}
            </div>
          )}
        </div>
        <div className="flex min-h-0 flex-1 flex-col overflow-hidden">{children}</div>
        {footer !== undefined && <div className="border-t border-bb-border">{footer}</div>}
        <div
          className="absolute bottom-0 right-0 h-5 w-5 cursor-nwse-resize"
          data-testid={testId ? `${testId}-resize-handle` : undefined}
          onMouseDown={startResize}
        >
          <div className="absolute bottom-1 right-1 h-2.5 w-2.5 border-b border-r border-bb-text-dim" />
        </div>
      </section>
    </div>
  );
}
