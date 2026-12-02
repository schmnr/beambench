import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import i18n from '../i18n';
import { useAppStore } from '../stores/appStore';
import { useNotificationStore } from '../stores/notificationStore';
import { appService } from './appService';
import { reportSettingsSaveFailure, saveSettingsOrNotify } from './settingsSaveFailure';

vi.mock('./appService', () => ({
  appService: { updateSettings: vi.fn() },
}));

const FAILURE =
  '[settings_save_failed] Beam Bench could not save your settings to disk (settings: Permission denied). Changes made now will be lost when the app closes.';

describe('settings save failures', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    useNotificationStore.setState({ notifications: [] });
  });
  afterEach(() => {
    useNotificationStore.setState({ notifications: [] });
  });

  it('tells the user when the backend could not write settings to disk', () => {
    const push = vi.spyOn(useNotificationStore.getState(), 'push');

    reportSettingsSaveFailure({
      type: 'app.settings.save_failed',
      timestamp: '',
      payload: { message: FAILURE },
    });

    // The warning stays until dismissed: the loss only shows at next launch.
    expect(push).toHaveBeenCalledWith(i18n.t('errors.settings_save_failed'), 'error', {
      autoDismissMs: null,
    });
    expect(useNotificationStore.getState().notifications).toHaveLength(1);
  });

  it('shows one warning however many saves fail', () => {
    for (let i = 0; i < 3; i += 1) {
      reportSettingsSaveFailure({
        type: 'app.settings.save_failed',
        timestamp: '',
        payload: { message: FAILURE },
      });
    }
    expect(useNotificationStore.getState().notifications).toHaveLength(1);
  });

  it('ignores other events', () => {
    reportSettingsSaveFailure({ type: 'app.settings.updated', timestamp: '', payload: {} });
    expect(useNotificationStore.getState().notifications).toHaveLength(0);
  });

  it('reports a rejected settings change that nothing is waiting for', async () => {
    vi.mocked(appService.updateSettings).mockRejectedValue(new Error('Invalid grid spacing: 0'));

    saveSettingsOrNotify({ grid_spacing_mm: 0 });
    await vi.waitFor(() =>
      expect(useNotificationStore.getState().notifications).toHaveLength(1),
    );

    const [notification] = useNotificationStore.getState().notifications;
    expect(notification.type).toBe('error');
    expect(notification.message).toContain('Invalid grid spacing: 0');
    expect(useAppStore.getState().error).toContain('Invalid grid spacing: 0');
  });
});
