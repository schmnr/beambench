import { useEffect, useId, useRef, useState, useCallback } from 'react';
import { createPortal } from 'react-dom';
import { formatHotkeyLabel } from '../../commands/hotkeyLabel';
import { isMacPlatform } from '../../utils/platform';

const SUBMENU_ARROW = '▸';
const CHECK_GLYPH = '✓';

export interface ContextMenuItem {
  id: string;
  label: string;
  /** Raw hotkey spec as the command registry stores it (`Ctrl+Shift+c`); formatted for display here. */
  shortcut?: string;
  disabled?: boolean;
  onClick: () => void;
}

export interface ContextMenuSeparator {
  type: 'separator';
}

export interface ContextMenuSubmenu {
  type: 'submenu';
  id: string;
  label: string;
  /** Disables the parent. A parent whose children are all disabled is disabled too. */
  disabled?: boolean;
  children: ContextMenuEntry[];
}

export interface ContextMenuCheckItem {
  type: 'check';
  id: string;
  label: string;
  checked: boolean;
  onClick: () => void;
}

export type ContextMenuEntry =
  | ContextMenuItem
  | ContextMenuSeparator
  | ContextMenuSubmenu
  | ContextMenuCheckItem;

export function isSeparator(entry: ContextMenuEntry): entry is ContextMenuSeparator {
  return 'type' in entry && entry.type === 'separator';
}

export function isSubmenu(entry: ContextMenuEntry): entry is ContextMenuSubmenu {
  return 'type' in entry && entry.type === 'submenu';
}

export function isCheckItem(entry: ContextMenuEntry): entry is ContextMenuCheckItem {
  return 'type' in entry && entry.type === 'check';
}

/**
 * Whether an entry cannot be activated. Separators never can. A submenu parent
 * is disabled by its own flag or when none of its children can be activated.
 */
export function isEntryDisabled(entry: ContextMenuEntry): boolean {
  if (isSeparator(entry)) return true;
  if (isCheckItem(entry)) return false;
  if (isSubmenu(entry)) return Boolean(entry.disabled) || entry.children.every(isEntryDisabled);
  return Boolean(entry.disabled);
}

export interface ContextMenuProps {
  x: number;
  y: number;
  items: ContextMenuEntry[];
  onClose: () => void;
}

type InitialFocus = 'container' | 'first' | 'none';
const FOCUS_CONTAINER: InitialFocus = 'container';
const FOCUS_FIRST: InitialFocus = 'first';
const FOCUS_NONE: InitialFocus = 'none';

/** How long typed letters keep adding to one typeahead search. */
const TYPEAHEAD_RESET_MS = 500;

/** Menu surface (mockup `.menu`): elevated, panel radius, 4 px padding, ring in the popover shadow. */
const MENU_SURFACE_CLASS = 'fixed min-w-[180px] rounded-bb-panel bg-bb-surface-elevated p-1 shadow-bb-popover';

/** Mockup `--accent-soft`: 0.14 in dark, 0.10 in light (theme variant as in Tooltip). */
const ACCENT_SOFT = "bg-bb-accent/[0.14] [html[data-theme='light']_&]:bg-bb-accent/10";
const ACCENT_SOFT_HOVER = "hover:bg-bb-accent/[0.14] [html[data-theme='light']_&]:hover:bg-bb-accent/10";

/** Menu row (mockup `.menu` items): 30 px high, 8 px padding, 6 px radius, soft text, soft accent highlight. */
function menuRowClass(highlighted: boolean, disabled: boolean): string {
  const base = 'w-full h-[30px] text-left px-2 rounded-[6px] text-label flex items-center';
  if (disabled) return `${base} text-bb-text-dim cursor-default${highlighted ? ' bg-bb-hover' : ''}`;
  return `${base} ${
    highlighted
      ? `${ACCENT_SOFT} text-bb-text`
      : `text-bb-text-soft ${ACCENT_SOFT_HOVER} hover:text-bb-text`
  }`;
}

/** Renders a single submenu panel, positioned relative to the parent item. */
function SubmenuPanel({
  items,
  parentRect,
  labelledBy,
  onClose,
  onCloseSubmenu,
  autoFocus,
}: {
  items: ContextMenuEntry[];
  parentRect: DOMRect;
  labelledBy: string;
  onClose: () => void;
  onCloseSubmenu: () => void;
  autoFocus: boolean;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [pos, setPos] = useState<{ left: number; top: number }>({
    left: parentRect.right,
    top: parentRect.top,
  });

  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    let left = parentRect.right;
    let top = parentRect.top;
    // Flip to left if right edge overflows
    if (left + rect.width > window.innerWidth) {
      left = parentRect.left - rect.width;
    }
    if (top + rect.height > window.innerHeight) {
      top = window.innerHeight - rect.height - 4;
    }
    if (left < 0) left = 4;
    if (top < 0) top = 4;
    setPos({ left, top });
  }, [parentRect]);

  return (
    <MenuList
      containerRef={ref}
      className={`${MENU_SURFACE_CLASS} z-[101]`}
      style={{ left: pos.left, top: pos.top }}
      testId="context-submenu"
      labelledBy={labelledBy}
      items={items}
      onClose={onClose}
      onCloseSubmenu={onCloseSubmenu}
      initialFocus={autoFocus ? FOCUS_FIRST : FOCUS_NONE}
    />
  );
}

/**
 * A role="menu" list of entries, shared between the root menu and submenus.
 * Keys pressed on any item bubble to this container, which handles them and
 * stops them there so canvas and app shortcuts do not also act on them.
 */
function MenuList({
  containerRef,
  className,
  style,
  testId,
  labelledBy,
  onContextMenu,
  items,
  onClose,
  onCloseSubmenu,
  initialFocus,
}: {
  containerRef: React.RefObject<HTMLDivElement | null>;
  className: string;
  style: React.CSSProperties;
  testId: string;
  labelledBy?: string;
  onContextMenu?: (e: React.MouseEvent) => void;
  items: ContextMenuEntry[];
  onClose: () => void;
  /** Called by ArrowLeft or Escape: closes this submenu and returns focus to its parent. */
  onCloseSubmenu?: () => void;
  /**
   * Where focus goes on mount: `container` focuses the menu itself with no row
   * highlighted (the root menu), `first` the first enabled item (a submenu opened
   * by key), `none` leaves it (a submenu opened by hover).
   */
  initialFocus: InitialFocus;
}) {
  const idPrefix = useId();
  const [focusedIndex, setFocusedIndex] = useState(-1);
  const [openSubmenuIndex, setOpenSubmenuIndex] = useState<number | null>(null);
  // Whether the submenu was opened via keyboard (so it should auto-focus)
  const [submenuKeyboardOpened, setSubmenuKeyboardOpened] = useState(false);
  const itemRefs = useRef<(HTMLButtonElement | null)[]>([]);
  const submenuTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const typeaheadRef = useRef<{ text: string; at: number }>({ text: '', at: 0 });

  // Separators are skipped by the arrow keys; disabled items are not, as before.
  const isFocusable = useCallback(
    (i: number) => !isSeparator(items[i]),
    [items],
  );

  const firstEnabledIndex = useCallback(() => {
    const enabled = items.findIndex((entry) => !isEntryDisabled(entry));
    return enabled >= 0 ? enabled : items.findIndex((entry) => !isSeparator(entry));
  }, [items]);

  const lastEnabledIndex = useCallback(() => {
    for (let i = items.length - 1; i >= 0; i--) if (!isEntryDisabled(items[i])) return i;
    for (let i = items.length - 1; i >= 0; i--) if (!isSeparator(items[i])) return i;
    return -1;
  }, [items]);

  const moveFocus = useCallback(
    (dir: 1 | -1) => {
      setFocusedIndex((prev) => {
        // Nothing highlighted yet: the first key lands on the first or last enabled item.
        if (prev < 0) {
          const edge = dir === 1 ? firstEnabledIndex() : lastEnabledIndex();
          return edge >= 0 ? edge : prev;
        }
        let next = prev;
        for (let step = 0; step < items.length; step++) {
          next = (next + dir + items.length) % items.length;
          if (isFocusable(next)) return next;
        }
        return prev;
      });
    },
    [items.length, isFocusable, firstEnabledIndex, lastEnabledIndex],
  );

  const focusEdge = useCallback(
    (edge: 'first' | 'last') => {
      const order = items.map((_, i) => i);
      if (edge === 'last') order.reverse();
      const found = order.find(isFocusable);
      if (found !== undefined) setFocusedIndex(found);
    },
    [items, isFocusable],
  );

  const typeahead = useCallback(
    (char: string) => {
      const now = Date.now();
      const state = typeaheadRef.current;
      const single = char.toLowerCase();
      const joined = now - state.at < TYPEAHEAD_RESET_MS ? state.text + single : single;
      const find = (text: string) => {
        // A new search starts after the current item; a longer one may stay on it.
        const startOffset = text.length === 1 ? 1 : 0;
        for (let step = 0; step < items.length; step++) {
          // With nothing highlighted the search starts at the first item.
          const start = focusedIndex < 0 ? 0 : focusedIndex + startOffset;
          const i = (start + step) % items.length;
          const entry = items[i];
          if (!isSeparator(entry) && entry.label.toLowerCase().startsWith(text)) return i;
        }
        return -1;
      };
      // When the joined text matches nothing, the letter starts a new search.
      let text = joined;
      let found = find(joined);
      if (found < 0 && joined !== single) {
        text = single;
        found = find(single);
      }
      typeaheadRef.current = { text, at: now };
      if (found >= 0) setFocusedIndex(found);
    },
    [focusedIndex, items],
  );

  // Initial focus once per open. Guarded so callers that rebuild `items` on every
  // render do not snap it back.
  const autoFocusedRef = useRef(false);
  useEffect(() => {
    if (autoFocusedRef.current) return;
    if (initialFocus === 'container') {
      autoFocusedRef.current = true;
      containerRef.current?.focus({ preventScroll: true });
    } else if (initialFocus === 'first') {
      const first = firstEnabledIndex();
      if (first >= 0) {
        autoFocusedRef.current = true;
        setFocusedIndex(first);
      }
    }
  }, [initialFocus, firstEnabledIndex, containerRef]);

  // Keep DOM focus in sync
  useEffect(() => {
    if (focusedIndex >= 0 && itemRefs.current[focusedIndex]) {
      itemRefs.current[focusedIndex]?.focus({ preventScroll: true });
    }
  }, [focusedIndex]);

  const openSubmenuViaKeyboard = useCallback((index: number) => {
    if (isEntryDisabled(items[index])) return;
    setSubmenuKeyboardOpened(true);
    setOpenSubmenuIndex(index);
  }, [items]);

  const activate = useCallback(
    (index: number) => {
      const entry = items[index];
      if (!entry || isEntryDisabled(entry)) return;
      if (isSubmenu(entry)) {
        openSubmenuViaKeyboard(index);
      } else if (!isSeparator(entry)) {
        entry.onClick();
        onClose();
      }
    },
    [items, onClose, openSubmenuViaKeyboard],
  );

  const handleKeyDown = useCallback(
    (e: React.KeyboardEvent) => {
      const consume = () => {
        e.preventDefault();
        e.stopPropagation();
      };
      switch (e.key) {
        case 'ArrowDown':
          consume();
          moveFocus(1);
          return;
        case 'ArrowUp':
          consume();
          moveFocus(-1);
          return;
        case 'Home':
          consume();
          focusEdge('first');
          return;
        case 'End':
          consume();
          focusEdge('last');
          return;
        case 'ArrowRight':
          consume();
          if (focusedIndex >= 0 && isSubmenu(items[focusedIndex])) openSubmenuViaKeyboard(focusedIndex);
          return;
        case 'ArrowLeft':
          consume();
          onCloseSubmenu?.();
          return;
        case 'Enter':
        case ' ':
          consume();
          if (focusedIndex >= 0) activate(focusedIndex);
          return;
        case 'Escape':
          consume();
          if (onCloseSubmenu) onCloseSubmenu();
          else onClose();
          return;
        case 'Tab':
          consume();
          onClose();
          return;
      }
      // Every other plain key stays in the menu too (Delete, PageUp, F-keys), so the
      // app does not also act on it. Chords with Ctrl, Cmd or Alt pass.
      if (!e.ctrlKey && !e.metaKey && !e.altKey) {
        e.stopPropagation();
        if (e.key.length === 1) {
          consume();
          typeahead(e.key);
        }
      }
    },
    [activate, focusEdge, focusedIndex, items, moveFocus, onClose, onCloseSubmenu, openSubmenuViaKeyboard, typeahead],
  );

  const scheduleSubmenuOpen = useCallback((index: number) => {
    if (submenuTimerRef.current) clearTimeout(submenuTimerRef.current);
    submenuTimerRef.current = setTimeout(() => {
      setSubmenuKeyboardOpened(false);
      setOpenSubmenuIndex(index);
    }, 100);
  }, []);

  const scheduleSubmenuClose = useCallback(() => {
    if (submenuTimerRef.current) clearTimeout(submenuTimerRef.current);
    submenuTimerRef.current = setTimeout(() => setOpenSubmenuIndex(null), 200);
  }, []);

  const cancelSubmenuTimer = useCallback(() => {
    if (submenuTimerRef.current) {
      clearTimeout(submenuTimerRef.current);
      submenuTimerRef.current = null;
    }
  }, []);

  useEffect(() => cancelSubmenuTimer, [cancelSubmenuTimer]);

  /** Called when the child submenu closes by key: close it and re-focus the parent item. */
  const handleChildSubmenuClose = useCallback(() => {
    setOpenSubmenuIndex(null);
    setSubmenuKeyboardOpened(false);
    if (focusedIndex >= 0 && itemRefs.current[focusedIndex]) {
      itemRefs.current[focusedIndex]?.focus({ preventScroll: true });
    }
  }, [focusedIndex]);

  return (
    <div
      ref={containerRef}
      role="menu"
      aria-orientation="vertical"
      aria-labelledby={labelledBy}
      tabIndex={-1}
      className={`${className} outline-none focus-visible:!outline-none`}
      style={style}
      onContextMenu={onContextMenu}
      onKeyDown={handleKeyDown}
      data-testid={testId}
    >
      {items.map((entry, i) => {
        if (isSeparator(entry)) {
          return <div key={`sep-${i}`} role="separator" className="mx-1 my-1 border-t border-bb-border" />;
        }

        const isFocused = focusedIndex === i;
        const disabled = isEntryDisabled(entry);

        if (isSubmenu(entry)) {
          const isOpen = openSubmenuIndex === i && !disabled;
          const triggerId = `${idPrefix}-${i}`;
          return (
            <div
              key={entry.id}
              role="none"
              className="relative"
              onMouseEnter={() => {
                setFocusedIndex(i);
                if (disabled) cancelSubmenuTimer();
                else scheduleSubmenuOpen(i);
              }}
              onMouseLeave={disabled ? undefined : scheduleSubmenuClose}
            >
              <button
                ref={(el) => { itemRefs.current[i] = el; }}
                id={triggerId}
                type="button"
                role="menuitem"
                aria-haspopup="menu"
                aria-expanded={isOpen}
                disabled={disabled}
                className={`${menuRowClass(isFocused, disabled)} justify-between`}
                data-highlighted={isFocused || undefined}
                data-testid={`context-menu-item-${entry.id}`}
                tabIndex={-1}
                onClick={disabled ? undefined : () => {
                  cancelSubmenuTimer();
                  setSubmenuKeyboardOpened(false);
                  setOpenSubmenuIndex(i);
                }}
                onFocus={() => setFocusedIndex(i)}
              >
                <span className="flex items-center gap-1">
                  <span className="inline-block w-4" aria-hidden="true" />
                  {entry.label}
                </span>
                <span className="text-bb-text-muted text-hint ml-4" aria-hidden="true">{SUBMENU_ARROW}</span>
              </button>
              {isOpen && itemRefs.current[i] && (
                <SubmenuPanel
                  items={entry.children}
                  parentRect={itemRefs.current[i]!.getBoundingClientRect()}
                  labelledBy={triggerId}
                  onClose={onClose}
                  onCloseSubmenu={handleChildSubmenuClose}
                  autoFocus={submenuKeyboardOpened}
                />
              )}
            </div>
          );
        }

        if (isCheckItem(entry)) {
          return (
            <button
              key={entry.id}
              ref={(el) => { itemRefs.current[i] = el; }}
              type="button"
              role="menuitemcheckbox"
              aria-checked={entry.checked}
              className={menuRowClass(isFocused, false)}
              data-highlighted={isFocused || undefined}
              onClick={() => {
                entry.onClick();
                onClose();
              }}
              onMouseEnter={() => {
                setFocusedIndex(i);
                cancelSubmenuTimer();
              }}
              data-testid={`context-menu-item-${entry.id}`}
              tabIndex={-1}
              onFocus={() => setFocusedIndex(i)}
            >
              <span className="inline-block w-4 text-center text-bb-accent" aria-hidden="true">
                {entry.checked ? CHECK_GLYPH : ''}
              </span>
              <span className="ml-1">{entry.label}</span>
            </button>
          );
        }

        // Normal item
        return (
          <button
            key={entry.id}
            ref={(el) => { itemRefs.current[i] = el; }}
            type="button"
            role="menuitem"
            className={`${menuRowClass(isFocused, disabled)} justify-between`}
            data-highlighted={isFocused || undefined}
            onClick={
              disabled
                ? undefined
                : () => {
                    entry.onClick();
                    onClose();
                  }
            }
            disabled={disabled}
            onMouseEnter={() => {
              setFocusedIndex(i);
              cancelSubmenuTimer();
            }}
            data-testid={`context-menu-item-${entry.id}`}
            tabIndex={-1}
            onFocus={() => setFocusedIndex(i)}
          >
            <span className="flex items-center gap-1">
              <span className="inline-block w-4" aria-hidden="true" />
              {entry.label}
            </span>
            {entry.shortcut && (
              <span className="text-bb-text-muted text-hint ml-4">{formatHotkeyLabel(entry.shortcut, isMacPlatform())}</span>
            )}
          </button>
        );
      })}
    </div>
  );
}

export function ContextMenu({ x, y, items, onClose }: ContextMenuProps) {
  const menuRef = useRef<HTMLDivElement>(null);
  // Where focus was before the menu took it, so closing can give it back.
  const [focusBeforeOpen] = useState<Element | null>(() =>
    typeof document === 'undefined' ? null : document.activeElement,
  );

  // Viewport-edge clamping
  useEffect(() => {
    const el = menuRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    let left = x;
    let top = y;
    if (left + rect.width > window.innerWidth) {
      left = window.innerWidth - rect.width - 4;
    }
    if (top + rect.height > window.innerHeight) {
      top = window.innerHeight - rect.height - 4;
    }
    if (left < 0) left = 4;
    if (top < 0) top = 4;
    el.style.left = `${left}px`;
    el.style.top = `${top}px`;
  }, [x, y]);

  // Give focus back on close, unless something else (a dialog the item opened) has taken it.
  useEffect(() => () => {
    const active = document.activeElement;
    const focusWasLost = active === null || active === document.body || !active.isConnected;
    if (focusWasLost && focusBeforeOpen instanceof HTMLElement && focusBeforeOpen.isConnected) {
      focusBeforeOpen.focus({ preventScroll: true });
    }
  }, [focusBeforeOpen]);

  // Click-outside dismissal
  useEffect(() => {
    const handleMouseDown = (e: MouseEvent) => {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) {
        onClose();
      }
    };
    document.addEventListener('mousedown', handleMouseDown);
    return () => document.removeEventListener('mousedown', handleMouseDown);
  }, [onClose]);

  // Escape key dismissal (also when focus is outside the menu)
  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        onClose();
      }
    };
    document.addEventListener('keydown', handleKeyDown);
    return () => document.removeEventListener('keydown', handleKeyDown);
  }, [onClose]);

  // Scroll dismissal (capture phase)
  useEffect(() => {
    const handleScroll = () => onClose();
    document.addEventListener('scroll', handleScroll, true);
    return () => document.removeEventListener('scroll', handleScroll, true);
  }, [onClose]);

  return createPortal(
    <MenuList
      containerRef={menuRef}
      className={`${MENU_SURFACE_CLASS} z-[100]`}
      style={{ left: x, top: y }}
      onContextMenu={(e) => e.preventDefault()}
      testId="context-menu"
      items={items}
      onClose={onClose}
      initialFocus={FOCUS_CONTAINER}
    />,
    document.body,
  );
}
