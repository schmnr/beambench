import { onboardingService } from './onboardingService';

/** Sent on `window` when a newer laser catalog has been kept for use. */
export const LASER_CATALOG_UPDATED = 'beambench:laser-catalog-updated';

/**
 * Look for a newer laser catalog in the background. Nothing waits for it and
 * a failure changes nothing: the catalog in use stays usable.
 */
export function refreshLaserCatalog(): void {
  // Started inside a promise, so even a throw on the way is swallowed.
  void Promise.resolve()
    .then(() => onboardingService.refreshLaserCatalog())
    .then((result) => {
      if (result?.status === 'updated') window.dispatchEvent(new Event(LASER_CATALOG_UPDATED));
    })
    .catch(() => {
      // Offline or refused: the reason is in the bug report diagnostics.
    });
}
