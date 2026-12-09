import { createContext, useContext } from 'react';

/** Shared look of the G3 cards in the Laser panel. */
export const G3_CARD = 'space-y-2 rounded-md border border-bb-border bg-bb-surface p-2.5 text-xs';
export const G3_CARD_TITLE = 'text-xs font-medium uppercase tracking-wider text-bb-accent';
export const G3_BTN =
  'inline-flex items-center justify-center gap-1.5 rounded border border-bb-border bg-bb-surface-2 px-2 py-1.5 text-xs text-bb-text hover:bg-bb-hover disabled:cursor-default disabled:opacity-50';
export const G3_PRIMARY_BTN =
  'inline-flex items-center justify-center gap-1.5 rounded bg-bb-accent px-3 py-1.5 text-xs font-medium text-bb-on-accent hover:bg-bb-accent-hover disabled:cursor-default disabled:opacity-50';
export const G3_ICON_BTN =
  'inline-flex h-8 w-8 items-center justify-center rounded border border-bb-border bg-bb-surface-2 text-bb-text hover:bg-bb-hover disabled:cursor-default disabled:opacity-50';
export const G3_READOUT = 'font-mono text-sm tabular-nums text-bb-text';

/**
 * Where the service tools show their output. Inside the Service tools
 * section this is its Results list, so every tool reports in one place.
 * Elsewhere it is null and a tool shows its output next to its button.
 */
export const G3ResultsSlot = createContext<HTMLElement | null>(null);
export const useG3ResultsSlot = () => useContext(G3ResultsSlot);
