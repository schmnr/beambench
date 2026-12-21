import { createContext, useContext, useEffect, useState } from 'react';
import { disposeBrowserCameraSession } from '../../services/browserCameraCapture';
import { machineService } from '../../services/machineService';
import { useCameraStore } from '../../stores/cameraStore';

/** Shared look of the galvo cards in the Laser panel. */
export const BSL_CARD = 'space-y-2 rounded-bb-panel bg-bb-panel p-2.5 text-label shadow-bb-panel';
export const BSL_CARD_TITLE = 'text-label font-medium text-bb-text-muted';
/** A `<details>` summary in the galvo cards: a caret (BSL_SUMMARY_CARET) and a label-weight line. Put `group` on the details. */
export const BSL_SUMMARY =
  'flex cursor-pointer select-none list-none items-center gap-1.5 text-label font-medium text-bb-text-soft hover:text-bb-text [&::-webkit-details-marker]:hidden';
export const BSL_SUMMARY_CARET = 'shrink-0 text-bb-text-muted transition-transform motion-reduce:transition-none group-open:rotate-90';
export const BSL_READOUT = 'font-mono text-title font-medium tabular-nums text-bb-text';

/**
 * Where the service tools show their output. Inside the Service tools
 * section this is its Results list, so every tool reports in one place.
 * Elsewhere it is null and a tool shows its output next to its button.
 */
export const BslResultsSlot = createContext<HTMLElement | null>(null);
export const useBslResultsSlot = () => useContext(BslResultsSlot);

/**
 * Whether this computer can read a galvo laser's status directly over USB. It only
 * looks at this computer: a board is not contacted. What a connected laser can
 * do beyond that comes from its connection's capabilities.
 */
export function useBslAccess(): { status: boolean } {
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

/** Run something that needs the laser's focus camera, and let go of the camera after. */
export async function withFocusCamera<T>(run: () => Promise<T>): Promise<T> {
  const { focusRun, loading } = useCameraStore.getState();
  if (focusRun || loading) throw new Error('The laser is busy.');
  const owner = new AbortController();
  useCameraStore.setState({ focusRun: owner.signal });
  try {
    disposeBrowserCameraSession();
    return await run();
  } finally {
    // Also cancel any window request still opening the camera after Stop.
    owner.abort();
    disposeBrowserCameraSession();
    useCameraStore.setState({ focusRun: null });
  }
}
