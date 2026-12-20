import {
  cloneElement,
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
} from 'react';
import type { FocusEvent, KeyboardEvent, MouseEvent, PointerEvent, ReactElement } from 'react';
import { createPortal } from 'react-dom';

const SHOW_DELAY_MS = 400;
const POINTER_FOCUS_WINDOW_MS = 500;
const GAP = 6;
const MARGIN = 4;

interface TooltipProps {
  label: string;
  shortcut?: string | null;
  children: ReactElement;
}

type ChildProps = {
  onMouseEnter?: (e: MouseEvent<HTMLElement>) => void;
  onMouseLeave?: (e: MouseEvent<HTMLElement>) => void;
  onFocus?: (e: FocusEvent<HTMLElement>) => void;
  onBlur?: (e: FocusEvent<HTMLElement>) => void;
  onKeyDown?: (e: KeyboardEvent<HTMLElement>) => void;
  onPointerDown?: (e: PointerEvent<HTMLElement>) => void;
  'aria-describedby'?: string;
  disabled?: boolean;
};

/**
 * App-styled tooltip. Adds handlers to the child (no wrapper element) and
 * renders the bubble in a portal. Dark theme: near-black surface with a
 * button-border edge. Light theme: inverted (bb-text surface, bb-bg text).
 */
export function Tooltip({ label, shortcut, children }: TooltipProps) {
  const id = useId();
  const [open, setOpen] = useState(false);
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const anchor = useRef<HTMLElement | null>(null);
  // Time of the last pointer press; a focus right after it is mouse focus, not keyboard focus.
  const pointerPressedAt = useRef<number | null>(null);
  const bubble = useRef<HTMLDivElement | null>(null);
  const child = children as ReactElement<ChildProps>;
  const own = child.props;
  const disabled = own.disabled === true;

  const clearTimer = useCallback(() => {
    if (timer.current) clearTimeout(timer.current);
    timer.current = null;
  }, []);
  const hide = useCallback(() => {
    clearTimer();
    setOpen(false);
  }, [clearTimer]);
  const show = useCallback((el: HTMLElement, delay: number) => {
    if (disabled) return;
    anchor.current = el;
    clearTimer();
    if (delay === 0) setOpen(true);
    else timer.current = setTimeout(() => setOpen(true), delay);
  }, [clearTimer, disabled]);

  useEffect(() => {
    if (disabled) hide();
  }, [disabled, hide]);

  useEffect(() => clearTimer, [clearTimer]);

  const visible = open && label !== '' && !disabled;

  // Any scroll moves the anchor away from the bubble, so a visible tooltip just goes.
  useEffect(() => {
    if (!visible) return;
    window.addEventListener('scroll', hide, true);
    return () => window.removeEventListener('scroll', hide, true);
  }, [visible, hide]);

  useLayoutEffect(() => {
    if (!visible || !anchor.current || !bubble.current) {
      setPos(null);
      return;
    }
    const a = anchor.current.getBoundingClientRect();
    const b = bubble.current.getBoundingClientRect();
    const maxLeft = Math.max(MARGIN, window.innerWidth - b.width - MARGIN);
    const left = Math.min(Math.max(MARGIN, a.left + a.width / 2 - b.width / 2), maxLeft);
    let top = a.bottom + GAP;
    if (top + b.height > window.innerHeight - MARGIN) top = Math.max(MARGIN, a.top - GAP - b.height);
    setPos({ left, top });
  }, [visible, label, shortcut]);

  const describedBy = [own['aria-describedby'], visible ? id : undefined].filter(Boolean).join(' ') || undefined;

  const cloned = cloneElement(child, {
    onMouseEnter: (e: MouseEvent<HTMLElement>) => {
      own.onMouseEnter?.(e);
      show(e.currentTarget, SHOW_DELAY_MS);
    },
    onMouseLeave: (e: MouseEvent<HTMLElement>) => {
      own.onMouseLeave?.(e);
      hide();
    },
    onFocus: (e: FocusEvent<HTMLElement>) => {
      own.onFocus?.(e);
      const pressedAt = pointerPressedAt.current;
      pointerPressedAt.current = null;
      if (pressedAt !== null && Date.now() - pressedAt < POINTER_FOCUS_WINDOW_MS) return;
      show(e.currentTarget, 0);
    },
    onBlur: (e: FocusEvent<HTMLElement>) => {
      own.onBlur?.(e);
      hide();
    },
    onKeyDown: (e: KeyboardEvent<HTMLElement>) => {
      own.onKeyDown?.(e);
      if (e.key !== 'Escape') return;
      // An Escape that dismisses a visible tooltip is used up here, so it does not
      // also close an enclosing dialog. With no tooltip showing it passes through.
      if (visible) e.stopPropagation();
      hide();
    },
    onPointerDown: (e: PointerEvent<HTMLElement>) => {
      own.onPointerDown?.(e);
      pointerPressedAt.current = Date.now();
      hide();
    },
    'aria-describedby': describedBy,
  });

  return (
    <>
      {cloned}
      {visible
        ? createPortal(
            <div
              ref={bubble}
              id={id}
              role="tooltip"
              style={{
                position: 'fixed',
                left: pos?.left ?? 0,
                top: pos?.top ?? 0,
                visibility: pos ? 'visible' : 'hidden',
                pointerEvents: 'none',
                zIndex: 9950,
              }}
              className="flex items-center gap-2 max-w-[min(22rem,calc(100vw-1rem))] whitespace-normal [overflow-wrap:anywhere] rounded-[6px] border border-bb-button-border bg-bb-bg px-2 py-1 text-label text-bb-text [html[data-theme='light']_&]:border-transparent [html[data-theme='light']_&]:bg-bb-text [html[data-theme='light']_&]:text-bb-bg"
            >
              <span>{label}</span>
              {shortcut ? (
                <kbd className="shrink-0 whitespace-nowrap rounded-[4px] border border-current px-1 font-sans text-hint opacity-70">
                  {shortcut}
                </kbd>
              ) : null}
            </div>,
            document.body,
          )
        : null}
    </>
  );
}
