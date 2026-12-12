import i18n from '../i18n';
import { USB_ACCESS_REFUSED, wrapBackendError } from '../i18n/errors';
import { useNotificationStore } from '../stores/notificationStore';
import { machineService } from './machineService';

/**
 * Linux refuses a laser's USB port until a system rule allows it. Install
 * the rule (the desktop asks for the password) and say how it went.
 */
export async function allowUsbAccess(): Promise<void> {
  const { push } = useNotificationStore.getState();
  try {
    await machineService.allowUsbAccess();
    push(i18n.t('errors.usb_access_allowed'), 'success', { autoDismissMs: 15000 });
  } catch (error) {
    push(wrapBackendError(String(error)), 'error');
  }
}

/**
 * Show a failure. One caused by Linux refusing the USB port stays on screen
 * and carries the button that fixes it.
 */
export function notifyMachineError(message: string): void {
  const { push } = useNotificationStore.getState();
  if (!message.includes(USB_ACCESS_REFUSED)) {
    push(wrapBackendError(message), 'error');
    return;
  }
  push(wrapBackendError(message), 'error', {
    actionLabel: i18n.t('errors.usb_access_allow'),
    onAction: () => { void allowUsbAccess(); },
    autoDismissMs: null,
  });
}
