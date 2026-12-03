import i18n from '../i18n';
import { useNotificationStore } from '../stores/notificationStore';
import { invoke } from './invoke';

const NOTICE_SHOWN_KEY = 'beambench-additional-laser-window-notice-shown';

/**
 * Tell the user, once, what an additional laser window does not share.
 *
 * Each additional window is its own copy of the app with its own settings
 * folder, seeded once from the first window. Nothing on screen says so, and a
 * profile edited in one window not appearing in another looks like lost work.
 * The flag lives in this window's own storage, so each window slot says it
 * once.
 */
export async function showAdditionalLaserWindowNoticeOnce(): Promise<void> {
  let number: number;
  try {
    number = await invoke<number>('get_laser_window_number');
  } catch {
    return;
  }
  if (!(number > 1)) return;
  try {
    if (window.localStorage.getItem(NOTICE_SHOWN_KEY)) return;
    window.localStorage.setItem(NOTICE_SHOWN_KEY, '1');
  } catch {
    // Without storage the notice cannot be remembered. Showing it on every
    // start would be noise, so say nothing.
    return;
  }
  useNotificationStore
    .getState()
    .push(i18n.t('notifications.additional_laser_window'), 'info', { autoDismissMs: null });
}
