import { useState, useRef, useCallback, useEffect, useId } from 'react';
import { createPortal } from 'react-dom';
import { useAppStore } from '../../stores/appStore';
import { getEffectiveHotkey, type CustomHotkeys } from '../../commands/commandRegistry';
import { formatHotkeyLabel } from '../../commands/hotkeyLabel';
import { isMacPlatform } from '../../utils/platform';
import { iconButtonClass, type IconButtonSize } from './IconButton';
import { Tooltip } from './Tooltip';
import { CommandTooltip } from './CommandTooltip';

export interface SubmenuItem {
  id: string;
  /** Icon for the flyout row. */
  icon: React.ReactNode;
  /** Icon for the trigger when this item is the last used one; defaults to `icon`. */
  railIcon?: React.ReactNode;
  label: string;
  /** Command whose shortcut the trigger tooltip and the menu row show. */
  commandId?: string;
}

interface ToolbarSubmenuButtonProps {
  items: SubmenuItem[];
  activeItemId: string;
  onSelect: (id: string) => void;
  isToolActive: boolean;
  disabled?: boolean;
  size?: IconButtonSize;
}

const LONG_PRESS_MS = 300;
const EMPTY_CUSTOM_HOTKEYS: CustomHotkeys = {};

/** Menu surface, as the shared context menu (mockup `.menu`). */
const MENU_SURFACE_CLASS = 'fixed z-[9999] min-w-[140px] rounded-bb-panel bg-bb-surface-elevated p-1 shadow-bb-popover';
/** Mockup `--accent-soft`: 0.14 in dark, 0.10 in light. */
const ACCENT_SOFT = "bg-bb-accent/[0.14] [html[data-theme='light']_&]:bg-bb-accent/10";
const ACCENT_SOFT_HOVER = "hover:bg-bb-accent/[0.14] [html[data-theme='light']_&]:hover:bg-bb-accent/10";

/** Menu row, as the shared context menu: 30 px high, 6 px radius, soft accent highlight; the armed shape in accent. */
function menuRowClass(highlighted: boolean, checked: boolean): string {
  const base = 'w-full h-[30px] flex items-center gap-2 px-2 rounded-[6px] text-left text-label';
  const text = checked ? 'text-bb-accent' : highlighted ? 'text-bb-text' : 'text-bb-text-soft hover:text-bb-text';
  return `${base} ${text} ${highlighted ? ACCENT_SOFT : ACCENT_SOFT_HOVER}`;
}

/**
 * Rail split button: a click arms the last used item, a long press or the
 * corner mark opens a flyout of all items. From the keyboard, Enter or Space
 * arms like a click, and ArrowRight or Alt+ArrowDown opens the flyout, a
 * role="menu" list driven by the arrow keys.
 */
export function ToolbarSubmenuButton({
  items,
  activeItemId,
  onSelect,
  isToolActive,
  disabled,
  size = 'sm',
}: ToolbarSubmenuButtonProps) {
  const [open, setOpen] = useState(false);
  // Item with keyboard focus; -1 while the flyout was opened by pointer.
  const [focusIndex, setFocusIndex] = useState(-1);
  const btnRef = useRef<HTMLButtonElement>(null);
  const flyoutRef = useRef<HTMLDivElement>(null);
  const itemRefs = useRef<(HTMLButtonElement | null)[]>([]);
  const timerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const didLongPressRef = useRef(false);
  const triggerId = useId();
  const menuId = useId();
  const customHotkeys = useAppStore((s) => s.settings?.custom_hotkeys ?? EMPTY_CUSTOM_HOTKEYS);

  const activeItem = items.find((i) => i.id === activeItemId) ?? items[0];

  const [flyoutPos, setFlyoutPos] = useState({ top: 0, left: 0 });

  const openMenu = useCallback((focus: number = -1) => {
    if (btnRef.current) {
      const rect = btnRef.current.getBoundingClientRect();
      setFlyoutPos({ top: rect.top, left: rect.right + 2 });
    }
    setFocusIndex(focus);
    setOpen(true);
  }, []);

  const closeMenu = useCallback((returnFocus = false) => {
    setOpen(false);
    setFocusIndex(-1);
    if (returnFocus) btnRef.current?.focus({ preventScroll: true });
  }, []);

  const handleSelect = useCallback(
    (id: string, returnFocus = false) => {
      onSelect(id);
      closeMenu(returnFocus);
    },
    [onSelect, closeMenu],
  );

  // Long-press detection
  const handlePointerDown = useCallback(
    (e: React.PointerEvent) => {
      if (disabled) return;
      didLongPressRef.current = false;
      timerRef.current = setTimeout(() => {
        didLongPressRef.current = true;
        openMenu();
      }, LONG_PRESS_MS);
      // Prevent text selection during long-press
      e.preventDefault();
    },
    [disabled, openMenu],
  );

  const handlePointerUp = useCallback(() => {
    if (timerRef.current) {
      clearTimeout(timerRef.current);
      timerRef.current = null;
    }
    // If it was a short click (not long-press), activate the current sub-tool
    if (!didLongPressRef.current && !disabled) {
      onSelect(activeItemId);
    }
  }, [disabled, onSelect, activeItemId]);

  const handlePointerLeave = useCallback(() => {
    if (timerRef.current) {
      clearTimeout(timerRef.current);
      timerRef.current = null;
    }
  }, []);

  // Pointer clicks arm through pointerup; a click with no pointer (detail 0, as
  // assistive technology sends) arms the current sub-tool the same way.
  const handleClick = useCallback(
    (e: React.MouseEvent) => {
      if (e.detail === 0 && !disabled) onSelect(activeItemId);
    },
    [disabled, onSelect, activeItemId],
  );

  const handleTriggerKeyDown = useCallback(
    (e: React.KeyboardEvent) => {
      if (disabled) return;
      if (e.key === 'Enter' || e.key === ' ') {
        // Handled here so the native click (detail 0) does not arm a second time.
        e.preventDefault();
        e.stopPropagation();
        onSelect(activeItemId);
      } else if (e.key === 'ArrowRight' || (e.key === 'ArrowDown' && e.altKey)) {
        e.preventDefault();
        e.stopPropagation();
        openMenu(Math.max(0, items.findIndex((i) => i.id === activeItemId)));
      }
    },
    [disabled, onSelect, activeItemId, openMenu, items],
  );

  const handleMenuKeyDown = useCallback(
    (e: React.KeyboardEvent) => {
      // Every key pressed in the flyout stays in it, so the app does not also act on it
      // (ArrowRight nudging the selection, Delete deleting it). Chords with Ctrl, Cmd
      // or Alt pass, as in the shared context menu.
      if (!e.ctrlKey && !e.metaKey && !e.altKey) e.stopPropagation();
      const consume = () => {
        e.preventDefault();
        e.stopPropagation();
      };
      const count = items.length;
      switch (e.key) {
        case 'ArrowDown':
          consume();
          setFocusIndex((i) => (i + 1 + count) % count);
          return;
        case 'ArrowUp':
          consume();
          setFocusIndex((i) => (i < 0 ? count - 1 : (i - 1 + count) % count));
          return;
        case 'Home':
          consume();
          setFocusIndex(0);
          return;
        case 'End':
          consume();
          setFocusIndex(count - 1);
          return;
        case 'Enter':
        case ' ': {
          consume();
          // The row the key was pressed on, else the keyboard row.
          const target = itemRefs.current.indexOf(e.target as HTMLButtonElement);
          const index = target >= 0 ? target : focusIndex;
          if (index >= 0) handleSelect(items[index].id, true);
          return;
        }
        case 'Escape':
        case 'ArrowLeft':
          consume();
          closeMenu(true);
          return;
        case 'Tab':
          consume();
          closeMenu(true);
          return;
      }
    },
    [items, focusIndex, handleSelect, closeMenu],
  );

  // Corner arrow click — opens submenu immediately
  const handleArrowClick = useCallback(
    (e: React.MouseEvent) => {
      e.stopPropagation();
      e.preventDefault();
      if (!disabled) openMenu();
    },
    [disabled, openMenu],
  );

  // Keep DOM focus on the keyboard item.
  useEffect(() => {
    if (open && focusIndex >= 0) itemRefs.current[focusIndex]?.focus({ preventScroll: true });
  }, [open, focusIndex]);

  // Dismiss on Escape or click outside
  useEffect(() => {
    if (!open) return;
    const handleKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') closeMenu();
    };
    const handleClick = (e: MouseEvent) => {
      const target = e.target as Node;
      if (btnRef.current?.contains(target)) return;
      if (flyoutRef.current?.contains(target)) return;
      closeMenu();
    };
    window.addEventListener('keydown', handleKey);
    window.addEventListener('pointerdown', handleClick);
    return () => {
      window.removeEventListener('keydown', handleKey);
      window.removeEventListener('pointerdown', handleClick);
    };
  }, [open, closeMenu]);

  // Clean up timer on unmount
  useEffect(() => {
    return () => {
      if (timerRef.current) clearTimeout(timerRef.current);
    };
  }, []);

  const shortcutFor = (commandId: string | undefined) => {
    const spec = commandId ? getEffectiveHotkey(commandId, customHotkeys) : null;
    return spec ? formatHotkeyLabel(spec, isMacPlatform()) : null;
  };

  const trigger = (
    <button
      ref={btnRef}
      id={triggerId}
      onPointerDown={handlePointerDown}
      onPointerUp={handlePointerUp}
      onPointerLeave={handlePointerLeave}
      onClick={handleClick}
      onKeyDown={handleTriggerKeyDown}
      disabled={disabled}
      aria-label={activeItem.label}
      aria-pressed={isToolActive}
      aria-haspopup="menu"
      aria-expanded={open}
      aria-controls={open ? menuId : undefined}
      className={`${iconButtonClass(size, isToolActive, Boolean(disabled))} relative select-none`}
    >
      {activeItem.railIcon ?? activeItem.icon}
      {/* Corner mark (mockup `.fly::after`): opens the flyout on click */}
      <span
        data-testid="shape-flyout-mark"
        aria-hidden="true"
        onPointerDown={(e) => { e.stopPropagation(); }}
        onPointerUp={(e) => { e.stopPropagation(); }}
        onClick={handleArrowClick}
        className="absolute bottom-0 right-0 flex h-3.5 w-3.5 cursor-pointer items-end justify-end pb-[5px] pr-[5px] text-bb-text-muted"
      >
        <svg width="4" height="4" viewBox="0 0 4 4" className="fill-current">
          <polygon points="0,4 4,0 4,4" />
        </svg>
      </span>
    </button>
  );

  return (
    <>
      {activeItem.commandId
        ? <CommandTooltip label={activeItem.label} commandId={activeItem.commandId}>{trigger}</CommandTooltip>
        : <Tooltip label={activeItem.label}>{trigger}</Tooltip>}

      {/* Flyout submenu */}
      {open &&
        createPortal(
          <div
            ref={flyoutRef}
            id={menuId}
            role="menu"
            aria-orientation="vertical"
            aria-labelledby={triggerId}
            onKeyDown={handleMenuKeyDown}
            className={MENU_SURFACE_CLASS}
            style={{ top: flyoutPos.top, left: flyoutPos.left }}
          >
            {items.map((item, i) => {
              const checked = item.id === activeItemId;
              const shortcut = shortcutFor(item.commandId);
              return (
                <button
                  key={item.id}
                  ref={(el) => { itemRefs.current[i] = el; }}
                  type="button"
                  role="menuitemradio"
                  aria-checked={checked}
                  tabIndex={-1}
                  onClick={() => handleSelect(item.id)}
                  onFocus={() => setFocusIndex(i)}
                  className={menuRowClass(focusIndex === i, checked)}
                >
                  <span className="flex h-4 w-4 shrink-0 items-center justify-center" aria-hidden="true">{item.icon}</span>
                  <span>{item.label}</span>
                  {shortcut ? <span className="ml-auto pl-4 text-hint text-bb-text-muted" aria-hidden="true">{shortcut}</span> : null}
                </button>
              );
            })}
          </div>,
          document.body,
        )}
    </>
  );
}
