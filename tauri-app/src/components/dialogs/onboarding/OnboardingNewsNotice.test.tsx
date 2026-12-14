import { StrictMode } from 'react';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import i18n from '../../../i18n';
import { invoke } from '../../../services/invoke';
import { useRemoteHostStore } from '../../../stores/remoteHostStore';
import { OnboardingNewsNotice } from './OnboardingNewsNotice';

vi.mock('../../../services/invoke', () => ({ invoke: vi.fn() }));

const laser = { id: 'second', brand_and_model: 'Sample Laser' };
const news = { laser_id: laser.id, new_steps: ['read_status'], new_recording_requests: [] };

describe('OnboardingNewsNotice', () => {
  let version: string;
  let dismissed: string | undefined;

  beforeEach(() => {
    version = '1.0';
    dismissed = undefined;
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      switch (command) {
        case 'onboarding_news':
          return dismissed === version ? [] : [news];
        case 'onboarding_list_lasers':
          return [{ id: 'first', brand_and_model: 'Other Laser' }, laser];
        case 'get_build_info':
          return { version };
        case 'onboarding_dismiss_notice':
          dismissed = (args as { appVersion: string }).appVersion;
          return;
        case 'onboarding_clear_session':
          return;
        default:
          throw new Error(command);
      }
    });
  });

  afterEach(() => {
    cleanup();
    useRemoteHostStore.setState({ enabled: false });
    vi.resetAllMocks();
  });

  it('Later hides the notice on subsequent launches until the app version changes', async () => {
    const first = render(<OnboardingNewsNotice />);
    fireEvent.click(await screen.findByRole('button', { name: 'Later' }));
    await waitFor(() => expect(screen.queryByRole('status')).toBeNull());
    expect(invoke).toHaveBeenCalledWith('onboarding_dismiss_notice', {
      id: laser.id,
      appVersion: '1.0',
    });
    first.unmount();

    const second = render(<OnboardingNewsNotice />);
    await act(async () => {});
    expect(screen.queryByRole('status')).toBeNull();
    second.unmount();

    version = '1.1';
    render(<OnboardingNewsNotice />);
    expect((await screen.findByRole('status')).textContent).toContain('Sample Laser');
  });

  it('opens one notice on the matching laser without dismissing it for this version', async () => {
    vi.mocked(invoke).mockResolvedValueOnce([news, { ...news, laser_id: 'first' }]);
    render(
      <StrictMode>
        <OnboardingNewsNotice />
      </StrictMode>,
    );
    expect((await screen.findByRole('status')).textContent).toContain('Sample Laser');
    fireEvent.click(screen.getByRole('button', { name: 'Open' }));
    const next = screen.getByTestId('onboarding-next').textContent;
    expect(next).toContain(laser.brand_and_model);
    expect(next).toContain(i18n.t('dialog.onboarding.read_status'));
    expect(dismissed).toBeUndefined();
    expect(vi.mocked(invoke).mock.calls.map(([command]) => command)).toEqual([
      'onboarding_news',
      'onboarding_list_lasers',
    ]);
    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(screen.queryByRole('status')).toBeNull();
  });

  it('skips all local requests in remote mode', async () => {
    useRemoteHostStore.setState({ enabled: true });
    render(<OnboardingNewsNotice />);
    await act(async () => {});
    expect(invoke).not.toHaveBeenCalled();
    expect(screen.queryByRole('status')).toBeNull();
  });

  it('stops before loading laser details when remote mode is enabled during the check', async () => {
    render(<OnboardingNewsNotice />);
    await act(async () => {
      useRemoteHostStore.setState({ enabled: true });
    });
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole('status')).toBeNull();
  });

  it('leaves startup quiet if the service is unavailable', async () => {
    vi.mocked(invoke).mockRejectedValueOnce(new Error('offline'));
    render(<OnboardingNewsNotice />);
    await act(async () => {});
    expect(screen.queryByRole('status')).toBeNull();
  });

  it('does not load laser details if the release has no news', async () => {
    vi.mocked(invoke).mockResolvedValueOnce([]);
    render(<OnboardingNewsNotice />);
    await act(async () => {});
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole('status')).toBeNull();
  });

  it('ignores stale news if the laser was forgotten', async () => {
    vi.mocked(invoke).mockResolvedValueOnce([news]).mockResolvedValueOnce([]);
    render(<OnboardingNewsNotice />);
    await act(async () => {});
    expect(screen.queryByRole('status')).toBeNull();
  });
});
