import {
  type MouseEvent as ReactMouseEvent,
  type ReactNode,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from 'react';
import { useTranslation } from 'react-i18next';
import { useFocusTrap } from '../../hooks/useFocusTrap';
import { X } from '../../icons';
import {
  fitFrameToApp,
  loadWindowFrame,
  resizeFrame,
  saveWindowFrame,
  type ResizeEdge,
  type WindowFrame,
} from '../../utils/windowFrame';
import { registerDialog, type DialogControls } from '../../commands/dialogControl';
import { IconButton } from './IconButton';
import { ResizeEdges } from './ResizeEdges';

interface MovableResizableDialogFrameProps {
  agentControls?: DialogControls;
  title: string;
  titleId: string;
  /** Also names the window when its size and position are remembered. */
  testId?: string;
  /**
   * Open where and how large the user left it. Default true. Off for a short
   * question, which should always appear in the middle.
   */
  rememberFrame?: boolean;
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
  /** Closes the dialog. Without it the close button is greyed out. */
  onRequestClose?: () => void;
  /** Greys out the close button while onRequestClose would refuse to close. */
  closeDisabled?: boolean;
  closeOnBackdropClick?: boolean;
  /**
   * Whether Escape calls onRequestClose. Default true. Off for a dialog that
   * closes from its backdrop and buttons only. An Escape pressed inside the
   * dialog still stops there; with focus on the page body it is not handled.
   */
  closeOnEscape?: boolean;
  zIndexClassName?: string;
  backdropClassName?: string;
  /** Shown in the title bar before the close button, which the frame draws itself. */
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
): WindowFrame {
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
  rememberFrame = true,
  backdropTestId,
  initialWidth,
  initialHeight,
  fitContent = false,
  minWidth,
  minHeight,
  agentControls,
  onRequestClose,
  closeDisabled = false,
  closeOnBackdropClick = false,
  closeOnEscape = true,
  zIndexClassName = 'z-[9700]',
  backdropClassName = 'bg-black/20',
  headerActions,
  children,
  footer,
  initialFocus,
}: MovableResizableDialogFrameProps) {
  const { t } = useTranslation();
  const frameId = rememberFrame ? testId : undefined;
  const [saved] = useState(() => (frameId ? loadWindowFrame(frameId) : null));
  const [frame, setFrame] = useState(() => {
    const centered = initialFrame(initialWidth, initialHeight, minWidth, minHeight);
    return saved
      ? fitFrameToApp({ ...centered, ...saved }, { width: minWidth, height: minHeight })
      : centered;
  });
  // The frame as last set, for handlers that run before React has drawn it.
  const frameRef = useRef(frame);
  const [userSized, setUserSized] = useState(saved?.width !== undefined);
  // For the mouse handlers, which may run again before React has.
  const userSizedRef = useRef(userSized);
  const fitting = fitContent && !userSized;
  const backdropRef = useRef<HTMLDivElement>(null);
  const gestureRef = useRef<{
    startX: number;
    startY: number;
    start: WindowFrame;
    /** Null while moving the whole dialog. */
    edge: ResizeEdge | null;
    changed: boolean;
  } | null>(null);
  const pressedInsideRef = useRef(false);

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

  useLayoutEffect(() => {
    if (!backdropRef.current) return;
    return registerDialog(backdropRef.current, {
      ...agentControls, name: testId ?? titleId, title, frame,
      close: closeDisabled ? undefined : onRequestClose,
      resize: (requested) => {
        const next = fitFrameToApp(requested, { width: minWidth, height: minHeight });
        frameRef.current = next;
        userSizedRef.current = true;
        setUserSized(true);
        setFrame(next);
        if (frameId) saveWindowFrame(frameId, next);
      },
    });
  });

  // Runs after the initial-focus effect above, so the backdrop (or the
  // initialFocus element) keeps focus while Tab cycling stays inside the dialog.
  useFocusTrap(backdropRef, true);

  useEffect(() => {
    const applyFrame = (next: WindowFrame) => {
      frameRef.current = next;
      setFrame(next);
    };
    const handleMouseMove = (event: MouseEvent) => {
      const gesture = gestureRef.current;
      if (!gesture) return;
      const { start, edge } = gesture;
      const dx = event.clientX - gesture.startX;
      const dy = event.clientY - gesture.startY;
      if (!gesture.changed && dx === 0 && dy === 0) return;
      gesture.changed = true;
      if (edge) {
        userSizedRef.current = true;
        setUserSized(true);
      }
      applyFrame(edge
        ? resizeFrame(start, edge, dx, dy, { width: minWidth, height: minHeight })
        : {
            ...start,
            left: clamp(start.left + dx, 0, Math.max(0, window.innerWidth - 80)),
            top: clamp(start.top + dy, 0, Math.max(0, window.innerHeight - 40)),
          });
    };
    const handleMouseUp = (event: MouseEvent) => {
      handleMouseMove(event);
      const gesture = gestureRef.current;
      gestureRef.current = null;
      if (!gesture?.changed || !frameId) return;
      const { left, top, width, height } = frameRef.current;
      saveWindowFrame(frameId, userSizedRef.current ? { left, top, width, height } : { left, top });
    };
    const handleWindowResize = () => {
      const current = frameRef.current;
      applyFrame({
        left: clamp(current.left, 0, Math.max(0, window.innerWidth - 80)),
        top: clamp(current.top, 0, Math.max(0, window.innerHeight - 40)),
        width: clamp(current.width, minWidth, Math.max(minWidth, window.innerWidth - current.left)),
        height: clamp(
          current.height,
          minHeight,
          Math.max(minHeight, window.innerHeight - current.top),
        ),
      });
    };
    document.addEventListener('mousemove', handleMouseMove);
    document.addEventListener('mouseup', handleMouseUp);
    window.addEventListener('resize', handleWindowResize);
    return () => {
      document.removeEventListener('mousemove', handleMouseMove);
      document.removeEventListener('mouseup', handleMouseUp);
      window.removeEventListener('resize', handleWindowResize);
    };
  }, [frameId, minHeight, minWidth]);

  const startDrag = (event: ReactMouseEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    event.preventDefault();
    gestureRef.current = {
      startX: event.clientX, startY: event.clientY, start: frameRef.current, edge: null, changed: false,
    };
  };

  const startResize = (edge: ResizeEdge, event: ReactMouseEvent<HTMLDivElement>) => {
    // A content-sized dialog starts its resize from the height it has on screen.
    const current = frameRef.current;
    const height = fitting
      ? Math.max(minHeight, dialogRef.current?.offsetHeight || current.height)
      : current.height;
    gestureRef.current = {
      startX: event.clientX, startY: event.clientY, start: { ...current, height }, edge, changed: false,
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
      onMouseDownCapture={(event) => {
        pressedInsideRef.current = event.target !== event.currentTarget;
      }}
      onClick={(event) => {
        // A drag that began in the dialog and ends outside it, such as a resize
        // or a text selection, also arrives here as a click. It is not one.
        const pressedInside = pressedInsideRef.current;
        pressedInsideRef.current = false;
        if (closeOnBackdropClick && !pressedInside && event.target === event.currentTarget) {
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
        className="bb-comfortable absolute flex min-h-0 flex-col rounded-[14px] bg-bb-panel shadow-bb-popover"
        style={{
          left: frame.left,
          top: frame.top,
          width: frame.width,
          ...(fitting ? { maxHeight: frame.height } : { height: frame.height }),
        }}
      >
        <div
          className="relative flex min-h-12 shrink-0 cursor-move select-none items-center justify-between gap-3 rounded-t-[14px] border-b border-bb-border px-[18px] py-3"
          data-testid={testId ? `${testId}-drag-handle` : undefined}
          onMouseDown={startDrag}
        >
          <h2 id={titleId} className="min-w-0 text-[15px] font-semibold text-bb-text">
            {title}
          </h2>
          <div
            className="flex shrink-0 items-center gap-2"
            onMouseDown={(event) => event.stopPropagation()}
          >
            {headerActions}
            <IconButton
              size="xs"
              icon={<X size={16} />}
              label={t('common.close')}
              onClick={() => onRequestClose?.()}
              disabled={closeDisabled || !onRequestClose}
            />
          </div>
        </div>
        <div className={`flex min-h-0 flex-1 flex-col overflow-hidden ${footer === undefined ? 'rounded-b-[14px]' : ''}`}>{children}</div>
        {footer !== undefined && <div className="overflow-hidden rounded-b-[14px] border-t border-bb-border">{footer}</div>}
        <ResizeEdges testId={testId} onResizeStart={startResize} />
      </section>
    </div>
  );
}
