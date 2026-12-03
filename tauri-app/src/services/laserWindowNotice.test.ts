import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { invoke } from './invoke';
import { showAdditionalLaserWindowNoticeOnce } from './laserWindowNotice';
import { useNotificationStore } from '../stores/notificationStore';

vi.mock('./invoke', () => ({ invoke: vi.fn(), invocationFailureContext: vi.fn() }));

const NOTICE =
  'This is an additional laser window. It started with a copy of your settings and machine profiles. Later changes made in other windows are not shared with it, and neither are custom materials, macros or art libraries.';

function windowNumber(number: number) {
  vi.mocked(invoke).mockImplementation(async (command: string) =>
    command === 'get_laser_window_number' ? number : undefined,
  );
}

describe('additional laser window notice', () => {
  beforeEach(() => {
    window.localStorage.clear();
    useNotificationStore.setState({ notifications: [] });
  });
  afterEach(() => {
    window.localStorage.clear();
    useNotificationStore.setState({ notifications: [] });
  });

  it('says nothing in the first window', async () => {
    windowNumber(1);
    await showAdditionalLaserWindowNoticeOnce();
    expect(useNotificationStore.getState().notifications).toHaveLength(0);
  });

  it('explains once that an additional window keeps its own settings', async () => {
    windowNumber(2);

    await showAdditionalLaserWindowNoticeOnce();

    const [notice] = useNotificationStore.getState().notifications;
    expect(notice).toMatchObject({ message: NOTICE, type: 'info' });

    // Not again the next time this window starts.
    useNotificationStore.setState({ notifications: [] });
    await showAdditionalLaserWindowNoticeOnce();
    expect(useNotificationStore.getState().notifications).toHaveLength(0);
  });

  it('stays quiet when the window number cannot be read', async () => {
    vi.mocked(invoke).mockRejectedValue(new Error('unavailable'));
    await showAdditionalLaserWindowNoticeOnce();
    expect(useNotificationStore.getState().notifications).toHaveLength(0);
  });
});
