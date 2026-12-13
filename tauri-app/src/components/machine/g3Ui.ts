import { createContext, useContext, useEffect, useState } from 'react';
import { disposeBrowserCameraSession } from '../../services/browserCameraCapture';
import { machineService } from '../../services/machineService';
import { useCameraStore } from '../../stores/cameraStore';

/** Shared look of the G3 cards in the Laser panel. */
export const G3_CARD = 'space-y-2 rounded-bb-panel bg-bb-panel p-2.5 text-label shadow-bb-panel';
export const G3_CARD_TITLE = 'text-label font-medium text-bb-text-muted';
export const G3_BTN =
  'inline-flex min-h-bb-control items-center justify-center gap-1.5 rounded-bb-control py-1 bg-bb-surface-2 px-2.5 text-label font-medium text-bb-text shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))] transition-colors hover:bg-bb-surface-3 disabled:cursor-default disabled:opacity-50';
export const G3_PRIMARY_BTN =
  'inline-flex min-h-bb-control items-center justify-center gap-1.5 rounded-bb-control py-1 bg-bb-accent px-3 text-label font-semibold text-bb-on-accent shadow-bb-raised transition-colors hover:bg-bb-accent-hover disabled:cursor-default disabled:opacity-50';
export const G3_ICON_BTN =
  'inline-flex h-bb-control w-bb-control items-center justify-center rounded-bb-control bg-bb-surface-2 text-bb-text shadow-[inset_0_0_0_1px_rgb(var(--bb-control-border))] transition-colors hover:bg-bb-surface-3 disabled:cursor-default disabled:opacity-50';
/** A `<details>` summary in the G3 cards: a caret (G3_SUMMARY_CARET) and a label-weight line. Put `group` on the details. */
export const G3_SUMMARY =
  'flex cursor-pointer select-none list-none items-center gap-1.5 text-label font-medium text-bb-text-soft hover:text-bb-text [&::-webkit-details-marker]:hidden';
export const G3_SUMMARY_CARET = 'shrink-0 text-bb-text-muted transition-transform motion-reduce:transition-none group-open:rotate-90';
export const G3_READOUT = 'font-mono text-title font-medium tabular-nums text-bb-text';

/**
 * Where the service tools show their output. Inside the Service tools
 * section this is its Results list, so every tool reports in one place.
 * Elsewhere it is null and a tool shows its output next to its button.
 */
export const G3ResultsSlot = createContext<HTMLElement | null>(null);
export const useG3ResultsSlot = () => useContext(G3ResultsSlot);

/**
 * Whether this computer can read a G3's status directly over USB. It only
 * looks at this computer: a board is not contacted. What a connected G3 can
 * do beyond that comes from its connection's capabilities.
 */
export function useG3Access(): { status: boolean } {
  const [status, setStatus] = useState(false);
  useEffect(() => {
    let current = true;
    void machineService.bslStatusAvailable().then(
      (available) => { if (current && available) setStatus(true); },
      () => {},
    );
    return () => { current = false; };
  }, []);
  return { status };
}

/** Run something that needs the G3's focus camera, and let go of the camera after. */
export async function withFocusCamera<T>(run: () => Promise<T>): Promise<T> {
  useCameraStore.setState({ autofocusing: true });
  try {
    disposeBrowserCameraSession();
    return await run();
  } finally {
    // Where the window took the focus images, let go of the camera again.
    disposeBrowserCameraSession();
    useCameraStore.setState({ autofocusing: false });
  }
}
