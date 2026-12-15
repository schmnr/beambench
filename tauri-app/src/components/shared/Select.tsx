import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState } from 'react';
import type { CSSProperties, KeyboardEvent, ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { Check, ChevronDown } from '../../icons';
import { Tooltip } from './Tooltip';

export interface SelectOption {
  value: string;
  label: string;
  /** Shown but not choosable (by mouse, keyboard or typeahead). A selected disabled option still shows as selected. */
  disabled?: boolean;
  /** Muted text after the label, joined with " · " (for example "Unsupported on this machine"). */
  secondary?: string;
  /**
   * A leading mark (a layer ColorDot), shown before the label in the list and in the
   * trigger while this option is selected. Decorative: it adds nothing to the name.
   */
  adornment?: ReactNode;
}

interface SelectProps {
  label: string;
  value: string;
  options: SelectOption[];
  onChange: (value: string) => void;
  disabled?: boolean;
  selectClassName?: string;
  /** Test id for the trigger. */
  testId?: string;
  /** Keep the label as the accessible name but do not show it (the trigger stands alone). */
  hideLabel?: boolean;
  /** Let a long visible label (an object name) shrink and truncate; the trigger keeps its width. */
  truncateLabel?: boolean;
  /** Let a long label wrap onto a second line instead of pushing the control out of a narrow column. */
  wrapLabel?: boolean;
  /** Id of the element that describes the select (aria-describedby on the trigger). */
  describedBy?: string;
}

const ROW_HEIGHT = 28;
const LIST_PADDING = 8;
const MAX_LIST_HEIGHT = 280;
const VIEWPORT_MARGIN = 8;
const GAP = 4;
const TYPEAHEAD_MS = 500;
const SECONDARY_SEPARATOR = ' · ';

/** The full text of an option, as a native select would show it. */
function optionText(option: SelectOption): string {
  return option.secondary ? `${option.label}${SECONDARY_SEPARATOR}${option.secondary}` : option.label;
}

/** True when the text in `el` is wider than the room it has (cut off with an ellipsis). */
function overflows(el: Element | null | undefined): boolean {
  return Boolean(el && el.scrollWidth > el.clientWidth);
}

function computePosition(trigger: HTMLElement, optionCount: number): CSSProperties {
  const rect = trigger.getBoundingClientRect();
  const wanted = Math.min(MAX_LIST_HEIGHT, Math.max(1, optionCount) * ROW_HEIGHT + LIST_PADDING);
  const below = window.innerHeight - rect.bottom - GAP - VIEWPORT_MARGIN;
  const above = rect.top - GAP - VIEWPORT_MARGIN;
  const up = below < wanted && above > below;
  const room = Math.max(ROW_HEIGHT, up ? above : below);
  const maxHeight = Math.min(MAX_LIST_HEIGHT, room);
  const minWidth = Math.max(rect.width, 96);
  const left = Math.max(VIEWPORT_MARGIN, Math.min(rect.left, window.innerWidth - minWidth - VIEWPORT_MARGIN));
  const maxWidth = window.innerWidth - 2 * VIEWPORT_MARGIN;
  const base: CSSProperties = { position: 'fixed', left, minWidth: Math.min(minWidth, maxWidth), maxWidth, maxHeight };
  return up
    ? { ...base, bottom: window.innerHeight - rect.top + GAP }
    : { ...base, top: rect.bottom + GAP };
}

export function Select({ label, value, options, onChange, disabled, selectClassName, testId, hideLabel, truncateLabel, wrapLabel, describedBy }: SelectProps) {
  const baseId = useId();
  const labelId = `${baseId}-label`;
  const listId = `${baseId}-list`;
  const optionId = (index: number) => `${baseId}-opt-${index}`;
  const triggerRef = useRef<HTMLButtonElement>(null);
  const listRef = useRef<HTMLUListElement>(null);
  const typed = useRef<{ text: string; timer: ReturnType<typeof setTimeout> | undefined }>({ text: '', timer: undefined });
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);
  const [position, setPosition] = useState<CSSProperties>({});
  const shownRef = useRef<HTMLSpanElement>(null);
  // Measured when the pointer or focus arrives, so a tooltip only appears for text that is cut off.
  const [triggerCutOff, setTriggerCutOff] = useState(false);
  const [cutOffOption, setCutOffOption] = useState<number | null>(null);

  const selectedIndex = options.findIndex((o) => o.value === value);
  const shownLabel = selectedIndex >= 0 ? optionText(options[selectedIndex]) : value;
  const shownAdornment = selectedIndex >= 0 ? options[selectedIndex].adornment : undefined;
  const enabled = (index: number) => Boolean(options[index]) && !options[index].disabled;
  /** The next choosable option from `from` in `direction`, or `from` when there is none. */
  const nextEnabled = (from: number, direction: 1 | -1) => {
    for (let index = from + direction; index >= 0 && index < options.length; index += direction) {
      if (enabled(index)) return index;
    }
    return from;
  };
  const firstEnabled = () => {
    const index = options.findIndex((o) => !o.disabled);
    return index >= 0 ? index : 0;
  };
  const lastEnabled = () => {
    for (let index = options.length - 1; index >= 0; index -= 1) if (enabled(index)) return index;
    return Math.max(0, options.length - 1);
  };

  const close = useCallback((refocus: boolean) => {
    setOpen(false);
    if (refocus) triggerRef.current?.focus();
  }, []);

  const openList = useCallback(() => {
    if (disabled || !triggerRef.current) return;
    // WebKit does not focus a button on click; the key handlers live on the trigger.
    triggerRef.current.focus();
    setPosition(computePosition(triggerRef.current, options.length));
    setActive(selectedIndex >= 0 ? selectedIndex : Math.max(0, options.findIndex((o) => !o.disabled)));
    setOpen(true);
  }, [disabled, options, selectedIndex]);

  const choose = useCallback(
    (index: number) => {
      const option = options[index];
      // A disabled option (shown because the project already uses it) is not choosable.
      if (option?.disabled) return;
      // As with a native select, picking the value already selected is not a change.
      if (option && option.value !== value) onChange(option.value);
      close(true);
    },
    [close, onChange, options, value],
  );

  // Close on outside press, window resize, or scrolling that moves the trigger.
  useEffect(() => {
    if (!open) return;
    const onPress = (e: MouseEvent) => {
      const target = e.target as Node | null;
      if (target && (triggerRef.current?.contains(target) || listRef.current?.contains(target))) return;
      setOpen(false);
    };
    // Only a scroll that moves the trigger (the document or one of its scrolling ancestors)
    // detaches the list from it; an unrelated scroll elsewhere leaves it open.
    const onScroll = (e: Event) => {
      const target = e.target;
      const trigger = triggerRef.current;
      if (target instanceof Node && listRef.current?.contains(target)) return;
      const movesTrigger = !(target instanceof Node) || target === document || (trigger !== null && target.contains(trigger));
      if (movesTrigger) setOpen(false);
    };
    const onResize = () => setOpen(false);
    document.addEventListener('mousedown', onPress);
    window.addEventListener('resize', onResize);
    window.addEventListener('scroll', onScroll, true);
    return () => {
      document.removeEventListener('mousedown', onPress);
      window.removeEventListener('resize', onResize);
      window.removeEventListener('scroll', onScroll, true);
    };
  }, [open]);

  useEffect(() => () => clearTimeout(typed.current.timer), []);

  // A pick changes the shown text while focus stays on the trigger (keyboard),
  // so measure it again: a short value that fits must not keep the tooltip.
  useLayoutEffect(() => {
    setTriggerCutOff(overflows(shownRef.current));
  }, [shownLabel]);

  useEffect(() => {
    if (disabled) setOpen(false);
  }, [disabled]);

  // Native document or window outside-press handlers (pickers, menus) must not see presses
  // inside the list as outside clicks. The list sits in a portal, outside its dialog or panel DOM.
  // Capture-phase listeners still run first and cannot be shielded from here.
  useEffect(() => {
    const list = listRef.current;
    if (!open || !list) return;
    const shield = (e: Event) => e.stopPropagation();
    const keepFocus = (e: Event) => {
      e.stopPropagation();
      e.preventDefault();
    };
    list.addEventListener('pointerdown', shield);
    list.addEventListener('mousedown', keepFocus);
    return () => {
      list.removeEventListener('pointerdown', shield);
      list.removeEventListener('mousedown', keepFocus);
    };
  }, [open]);

  // Once the list is measured, keep it inside the viewport horizontally.
  useLayoutEffect(() => {
    if (!open || !listRef.current || !triggerRef.current) return;
    const width = listRef.current.getBoundingClientRect().width;
    const rect = triggerRef.current.getBoundingClientRect();
    const left = Math.max(VIEWPORT_MARGIN, Math.min(rect.left, window.innerWidth - width - VIEWPORT_MARGIN));
    setPosition((p) => (p.left === left ? p : { ...p, left }));
  }, [open]);

  useLayoutEffect(() => {
    if (!open) return;
    document.getElementById(optionId(active))?.scrollIntoView?.({ block: 'nearest' });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, active]);

  const typeAhead = (char: string) => {
    const state = typed.current;
    clearTimeout(state.timer);
    state.text += char.toLowerCase();
    state.timer = setTimeout(() => {
      state.text = '';
    }, TYPEAHEAD_MS);
    const start = state.text.length === 1 ? active + 1 : active;
    for (let step = 0; step < options.length; step += 1) {
      const index = (start + step) % options.length;
      if (!options[index].disabled && options[index].label.toLowerCase().startsWith(state.text)) {
        setActive(index);
        return;
      }
    }
  };

  // Every key the list uses stops here, so window-level app shortcuts never see it.
  const onKeyDown = (e: KeyboardEvent<HTMLButtonElement>) => {
    if (disabled) return;
    if (!open) {
      if (['Enter', ' ', 'ArrowDown', 'ArrowUp'].includes(e.key)) {
        e.preventDefault();
        e.stopPropagation();
        openList();
      }
      return;
    }
    switch (e.key) {
      case 'ArrowDown':
        e.preventDefault();
        e.stopPropagation();
        setActive((i) => nextEnabled(i, 1));
        break;
      case 'ArrowUp':
        e.preventDefault();
        e.stopPropagation();
        setActive((i) => nextEnabled(i, -1));
        break;
      case 'Home':
        e.preventDefault();
        e.stopPropagation();
        setActive(firstEnabled());
        break;
      case 'End':
        e.preventDefault();
        e.stopPropagation();
        setActive(lastEnabled());
        break;
      case 'Enter':
      case ' ':
        e.preventDefault();
        e.stopPropagation();
        choose(active);
        break;
      case 'Escape':
        // Only the list closes; a surrounding dialog keeps its own Escape.
        e.preventDefault();
        e.stopPropagation();
        close(true);
        break;
      case 'Tab':
        // Focus still moves on; only the app's shortcuts are kept out.
        e.stopPropagation();
        close(false);
        break;
      default:
        // While the list is open every other key stays in it too (ArrowLeft nudging the
        // selection, Delete deleting it). Chords with Ctrl, Cmd or Alt pass, as in the
        // shared context menu.
        if (!e.ctrlKey && !e.metaKey && !e.altKey) {
          e.stopPropagation();
          if (e.key.length === 1) {
            e.preventDefault();
            typeAhead(e.key);
          }
        }
    }
  };

  const activeId = open && options[active] ? optionId(active) : undefined;

  return (
    <div className={`flex min-h-8 items-center justify-between gap-3 text-xs${truncateLabel ? ' min-w-0 flex-1' : ''}`}>
      <span
        id={labelId}
        className={hideLabel ? 'sr-only' : truncateLabel ? 'min-w-0 truncate text-bb-text-muted' : wrapLabel ? 'min-w-0 [overflow-wrap:anywhere] text-bb-text-muted' : 'shrink-0 text-bb-text-muted'}
        onClick={() => triggerRef.current?.focus()}
      >
        {label}
      </span>
      <Tooltip label={!open && triggerCutOff ? shownLabel : ''}>
        <button
          ref={triggerRef}
          type="button"
          role="combobox"
          aria-haspopup="listbox"
          aria-expanded={open}
          aria-controls={open ? listId : undefined}
          aria-labelledby={labelId}
          aria-describedby={describedBy}
          aria-activedescendant={activeId}
          data-testid={testId}
          disabled={disabled}
          onClick={() => (open ? close(false) : openList())}
          onKeyDown={onKeyDown}
          onMouseEnter={() => setTriggerCutOff(overflows(shownRef.current))}
          onFocus={() => setTriggerCutOff(overflows(shownRef.current))}
          style={selectClassName ? undefined : { minWidth: '6rem' }}
          className={`${selectClassName ?? ''} ${truncateLabel || wrapLabel ? 'shrink-0 ' : ''}inline-flex h-bb-control items-center justify-between gap-1.5 rounded-bb-control bg-bb-surface-2 pl-2.5 pr-2 text-left text-label text-bb-text shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))] transition-colors hover:bg-bb-surface-3 disabled:cursor-not-allowed disabled:opacity-50`}
        >
          {/* Every label is stacked in one cell so the trigger is as wide as the longest and never clips. */}
          <span className="grid min-w-0 flex-1">
            <span ref={shownRef} className="col-start-1 row-start-1 truncate">{shownLabel}</span>
            {options.map((o) => (
              <span key={o.value} aria-hidden className="invisible col-start-1 row-start-1 h-0 overflow-hidden whitespace-nowrap">
                {optionText(o)}
              </span>
            ))}
          </span>
          {/* Drawn first (order-first) but placed after the label in the DOM, so the label stays the first nested span. */}
          {shownAdornment ? <span aria-hidden className="order-first flex shrink-0">{shownAdornment}</span> : null}
          <ChevronDown size={12} className="shrink-0 text-bb-text-muted" aria-hidden />
        </button>
      </Tooltip>
      {open &&
        createPortal(
          <ul
            ref={listRef}
            id={listId}
            role="listbox"
            aria-labelledby={labelId}
            style={position}
            className="z-[9900] m-0 list-none overflow-y-auto rounded-[9px] bg-bb-surface-elevated p-1 shadow-bb-popover"
          >
            {options.map((o, index) => (
              <Tooltip key={o.value} label={cutOffOption === index ? optionText(o) : ''}>
                <li
                  id={optionId(index)}
                  role="option"
                  data-value={o.value}
                  aria-selected={index === selectedIndex}
                  aria-disabled={o.disabled || undefined}
                  onMouseMove={() => {
                    if (!o.disabled) setActive(index);
                  }}
                  onMouseEnter={(e) => setCutOffOption(overflows(e.currentTarget.querySelector('[data-option-label]')) ? index : null)}
                  onClick={() => choose(index)}
                  className={`flex h-7 items-center gap-2 whitespace-nowrap rounded-bb-control pl-2 pr-2 text-label ${
                    o.disabled ? 'cursor-default text-bb-text-disabled' : 'cursor-pointer text-bb-text'
                  } ${index === active && !o.disabled ? 'bg-bb-hover' : ''}`}
                >
                  {o.adornment ? <span aria-hidden className="flex shrink-0">{o.adornment}</span> : null}
                  <span data-option-label className="min-w-0 flex-1 truncate">
                    {o.label}
                    {o.secondary && (
                      <span className="text-bb-text-muted">{`${SECONDARY_SEPARATOR}${o.secondary}`}</span>
                    )}
                  </span>
                  {index === selectedIndex && <Check size={12} className="shrink-0 text-bb-accent" aria-hidden />}
                </li>
              </Tooltip>
            ))}
          </ul>,
          document.body,
        )}
    </div>
  );
}
