import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from 'react';
import { createPortal } from 'react-dom';
import { Check, ChevronDown, Clock3, Search, Star } from '../../icons';
import { Button } from '../shared/Button';
import { EmptyState } from '../shared/EmptyState';
import { IconToggleButton } from '../shared/IconToggleButton';

const RECENT_FONTS_KEY = 'beambench.recent-fonts';
const FAVORITE_FONTS_KEY = 'beambench.favorite-fonts';
const MAX_RECENT_FONTS = 6;
const MAX_VISIBLE_FONTS = 120;
const STAR_FILLED = 'currentColor';
/** Mockup `--accent-soft` for the highlighted row, as the shared context menu. */
const ACCENT_SOFT = "bg-bb-accent/[0.14] [html[data-theme='light']_&]:bg-bb-accent/10";

interface FontPickerProps {
  label: string;
  value: string;
  fonts: string[];
  onChange: (font: string) => void;
  searchLabel: string;
  recentLabel: string;
  favoritesLabel: string;
  allFontsLabel: string;
  noFontsFoundLabel: string;
  favoriteFontLabel: string;
  unfavoriteFontLabel: string;
  disabled?: boolean;
}

function readStoredFonts(key: string): string[] {
  try {
    const parsed = JSON.parse(localStorage.getItem(key) ?? '[]');
    return Array.isArray(parsed) ? parsed.filter((item): item is string => typeof item === 'string') : [];
  } catch {
    return [];
  }
}

function storeFonts(key: string, fonts: string[]) {
  try {
    localStorage.setItem(key, JSON.stringify(fonts));
    window.dispatchEvent(new Event('beambench:editor-choices'));
  } catch {
    // Font preferences are a convenience; private storage modes may reject writes.
  }
}

function uniqueFonts(fonts: string[]): string[] {
  const seen = new Set<string>();
  return fonts.filter((font) => {
    const key = font.toLocaleLowerCase();
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });
}

export function FontPicker({
  label,
  value,
  fonts,
  onChange,
  searchLabel,
  recentLabel,
  favoritesLabel,
  allFontsLabel,
  noFontsFoundLabel,
  favoriteFontLabel,
  unfavoriteFontLabel,
  disabled,
}: FontPickerProps) {
  const buttonRef = useRef<HTMLButtonElement>(null);
  const popoverRef = useRef<HTMLDivElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState('');
  const [activeIndex, setActiveIndex] = useState(0);
  const [recentFonts, setRecentFonts] = useState<string[]>(() => readStoredFonts(RECENT_FONTS_KEY));
  const [favoriteFonts, setFavoriteFonts] = useState<string[]>(() => readStoredFonts(FAVORITE_FONTS_KEY));
  useEffect(() => {
    const refresh = () => { setFavoriteFonts(readStoredFonts(FAVORITE_FONTS_KEY)); setRecentFonts(readStoredFonts(RECENT_FONTS_KEY)); };
    window.addEventListener('beambench:library-preferences', refresh);
    return () => window.removeEventListener('beambench:library-preferences', refresh);
  }, []);
  const [position, setPosition] = useState({ left: 0, top: 0, width: 240 });

  const availableFonts = useMemo(() => uniqueFonts([value, ...fonts]), [fonts, value]);
  const filteredFonts = useMemo(() => {
    const trimmed = query.trim().toLocaleLowerCase();
    const matching = trimmed
      ? availableFonts.filter((font) => font.toLocaleLowerCase().includes(trimmed))
      : availableFonts;
    const prioritized = trimmed
      ? matching
      : uniqueFonts([
          ...favoriteFonts.filter((font) => matching.includes(font)),
          ...recentFonts.filter((font) => matching.includes(font)),
          ...matching,
        ]);
    return prioritized.slice(0, MAX_VISIBLE_FONTS);
  }, [availableFonts, favoriteFonts, query, recentFonts]);

  const reposition = () => {
    const rect = buttonRef.current?.getBoundingClientRect();
    if (!rect) return;
    const width = Math.max(240, rect.width);
    const roomBelow = window.innerHeight - rect.bottom;
    const estimatedHeight = 330;
    setPosition({
      left: Math.min(rect.left, Math.max(8, window.innerWidth - width - 8)),
      top: roomBelow >= estimatedHeight || rect.top < estimatedHeight
        ? rect.bottom + 4
        : Math.max(8, rect.top - estimatedHeight - 4),
      width,
    });
  };

  useEffect(() => {
    if (!open) return;
    reposition();
    setQuery('');
    setActiveIndex(Math.max(0, filteredFonts.indexOf(value)));
    requestAnimationFrame(() => searchRef.current?.focus());

    const onPointerDown = (event: PointerEvent) => {
      const target = event.target as Node;
      if (!buttonRef.current?.contains(target) && !popoverRef.current?.contains(target)) setOpen(false);
    };
    const onViewportChange = () => reposition();
    document.addEventListener('pointerdown', onPointerDown);
    window.addEventListener('resize', onViewportChange);
    window.addEventListener('scroll', onViewportChange, true);
    return () => {
      document.removeEventListener('pointerdown', onPointerDown);
      window.removeEventListener('resize', onViewportChange);
      window.removeEventListener('scroll', onViewportChange, true);
    };
    // Opening is the only event that should reset the search field.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  useEffect(() => {
    setActiveIndex((index) => Math.min(index, Math.max(0, filteredFonts.length - 1)));
  }, [filteredFonts.length]);

  const chooseFont = (font: string) => {
    onChange(font);
    const nextRecent = uniqueFonts([font, ...recentFonts]).slice(0, MAX_RECENT_FONTS);
    setRecentFonts(nextRecent);
    storeFonts(RECENT_FONTS_KEY, nextRecent);
    setOpen(false);
  };

  const toggleFavorite = (font: string) => {
    const nextFavorites = favoriteFonts.includes(font)
      ? favoriteFonts.filter((item) => item !== font)
      : uniqueFonts([...favoriteFonts, font]).sort((a, b) => a.localeCompare(b));
    setFavoriteFonts(nextFavorites);
    storeFonts(FAVORITE_FONTS_KEY, nextFavorites);
  };

  const sectionLabel = (index: number) => {
    if (query.trim()) return null;
    const favorites = filteredFonts.filter((item) => favoriteFonts.includes(item));
    const recent = filteredFonts.filter((item) => !favoriteFonts.includes(item) && recentFonts.includes(item));
    if (index === 0 && favorites.length > 0) return favoritesLabel;
    if (index === favorites.length && recent.length > 0) return recentLabel;
    if (index === favorites.length + recent.length) return allFontsLabel;
    return null;
  };

  const closePicker = () => {
    setOpen(false);
    buttonRef.current?.focus();
  };

  /** Escape closes the picker at once (before a star tooltip can use it up). */
  const handlePopoverKeyDownCapture = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.key !== 'Escape') return;
    event.preventDefault();
    event.stopPropagation();
    closePicker();
  };

  /** Keys typed in the picker belong to it: none reach the canvas or app shortcuts. */
  const handlePopoverKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    event.stopPropagation();
  };

  return (
    <label className="flex min-h-bb-control items-center justify-between gap-2 text-label">
      <span className="min-w-0 text-bb-text-muted">{label}</span>
      <Button
        ref={buttonRef}
        disabled={disabled}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-label={`${label}: ${value}`}
        onClick={() => setOpen((current) => !current)}
        className="w-40 min-w-0 pr-2"
      >
        <span className="min-w-0 flex-1 truncate text-left font-normal" style={{ fontFamily: value }}>{value}</span>
        <ChevronDown size={12} className="shrink-0 text-bb-text-muted" aria-hidden />
      </Button>

      {open && createPortal(
        <div
          ref={popoverRef}
          className="fixed z-[80] overflow-hidden rounded-bb-panel bg-bb-surface-elevated shadow-bb-popover"
          style={{ left: position.left, top: position.top, width: position.width }}
          onKeyDownCapture={handlePopoverKeyDownCapture}
          onKeyDown={handlePopoverKeyDown}
        >
          <div className="p-1.5 shadow-[inset_0_-1px_0_rgb(var(--bb-border))]">
            <div className="flex h-bb-control items-center gap-2 rounded-bb-control bg-bb-input px-2 shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))]">
              <Search size={16} className="shrink-0 text-bb-text-muted" aria-hidden />
              <input role="combobox"
                ref={searchRef}
                aria-label={searchLabel}
                aria-expanded="true"
                aria-controls="font-picker-options"
                aria-autocomplete="list"
                aria-activedescendant={filteredFonts[activeIndex] ? `font-option-${activeIndex}` : undefined}
                value={query}
                placeholder={searchLabel}
                onChange={(event) => {
                  setQuery(event.target.value);
                  setActiveIndex(0);
                }}
                onKeyDown={(event) => {
                  if (event.key === 'ArrowDown') {
                    event.preventDefault();
                    setActiveIndex((index) => Math.min(filteredFonts.length - 1, index + 1));
                  } else if (event.key === 'ArrowUp') {
                    event.preventDefault();
                    setActiveIndex((index) => Math.max(0, index - 1));
                  } else if (event.key === 'Enter' && filteredFonts[activeIndex]) {
                    event.preventDefault();
                    chooseFont(filteredFonts[activeIndex]);
                  }
                }}
                className="min-w-0 flex-1 bg-transparent text-label text-bb-text placeholder:text-bb-text-muted"
              />
            </div>
          </div>

          <div className="max-h-[274px] overflow-y-auto p-1 scrollbar-safe-edge">
            <div id="font-picker-options" role="listbox" aria-label={label}>
              {filteredFonts.map((font, index) => {
                const favorite = favoriteFonts.includes(font);
                const heading = sectionLabel(index);
                return (
                  <div key={font}>
                    {heading ? (
                      <div className="flex items-center gap-1.5 px-2 pb-1 pt-2 text-hint font-medium text-bb-text-muted">
                        {heading === favoritesLabel ? <Star size={12} aria-hidden /> : heading === recentLabel ? <Clock3 size={12} aria-hidden /> : null}
                        {heading}
                      </div>
                    ) : null}
                    <div
                      id={`font-option-${index}`}
                      role="option"
                      aria-selected={font === value}
                      className={`group flex min-h-8 items-center gap-1 rounded-[6px] px-2 ${index === activeIndex ? ACCENT_SOFT : ''}`}
                      onMouseEnter={() => setActiveIndex(index)}
                    >
                      <button onClick={() => chooseFont(font)}
                        type="button"
                        className="flex min-w-0 flex-1 items-center gap-2 text-left"
                      >
                        <span className="flex w-4 shrink-0 text-bb-accent">{font === value ? <Check size={14} aria-hidden /> : null}</span>
                        <span className="truncate text-title font-normal text-bb-text" style={{ fontFamily: font }}>{font}</span>
                      </button>
                      <span className={favorite ? 'flex' : 'flex opacity-0 focus-within:opacity-100 group-hover:opacity-100'}>
                        <IconToggleButton
                          size="row"
                          active={favorite}
                          announcePressed={false}
                          label={`${favorite ? unfavoriteFontLabel : favoriteFontLabel}: ${font}`}
                          icon={<Star size={14} fill={STAR_FILLED} />}
                          inactiveIcon={<Star size={14} />}
                          onClick={() => toggleFavorite(font)}
                        />
                      </span>
                    </div>
                  </div>
                );
              })}
            </div>
            {filteredFonts.length === 0 ? <EmptyState title={noFontsFoundLabel} /> : null}
          </div>
        </div>,
        document.body,
      )}
    </label>
  );
}
