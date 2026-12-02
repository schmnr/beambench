import { wrapBackendError } from '../i18n/errors';
import { useAppStore } from '../stores/appStore';
import { useNotificationStore } from '../stores/notificationStore';
import type { AppEvent } from '../types/events';
import type { AppSettingsUpdate } from './appService';

/**
 * Show the backend's "settings could not be written to disk" warning.
 *
 * The change still applies for this session, so nothing else on screen tells
 * the user it will be gone at the next launch. The warning stays until it is
 * dismissed; repeated failures reuse the one toast.
 */
export function reportSettingsSaveFailure(event: AppEvent): void {
  if (event.type !== 'app.settings.save_failed') return;
  const message = (event.payload as { message?: unknown } | undefined)?.message;
  useNotificationStore
    .getState()
    .push(wrapBackendError(typeof message === 'string' ? message : '[settings_save_failed]'), 'error', {
      autoDismissMs: null,
    });
}

/**
 * Change a setting from a control that does not wait for the result. A
 * rejected change is shown instead of becoming an unhandled promise.
 */
export function saveSettingsOrNotify(updates: AppSettingsUpdate): void {
  void useAppStore
    .getState()
    .updateSettings(updates)
    .catch((error: unknown) => {
      useNotificationStore.getState().push(wrapBackendError(String(error)), 'error');
    });
}
