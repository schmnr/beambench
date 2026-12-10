import { createContext, useContext, useEffect, useState } from 'react';
import { disposeBrowserCameraSession } from '../../services/browserCameraCapture';
import { machineService } from '../../services/machineService';
import { useCameraStore } from '../../stores/cameraStore';

/** Shared look of the G3 cards in the Laser panel. */
export const G3_CARD = 'space-y-2 rounded-md border border-bb-control-border/45 bg-bb-surface p-2.5 text-xs';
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

/**
 * What this computer can do with a G3. `control` needs the controller library
 * and covers framing, focus and jobs. `status` is reading the board, which
 * also works directly over USB. Both only look at this computer: a board is
 * not contacted.
 */
export function useG3Access(): { control: boolean; status: boolean; statusOnly: boolean } {
  const [access, setAccess] = useState({ control: false, status: false });
  useEffect(() => {
    let current = true;
    void Promise.all([machineService.bslSdkAvailable(), machineService.bslStatusAvailable()]).then(
      // Nothing to update on a computer that can do neither.
      ([control, status]) => { if (current && (control || status)) setAccess({ control, status }); },
      () => {},
    );
    return () => { current = false; };
  }, []);
  return { ...access, statusOnly: access.status && !access.control };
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
