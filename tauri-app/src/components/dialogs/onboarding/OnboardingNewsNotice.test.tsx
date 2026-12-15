import { StrictMode } from 'react';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import i18n from '../../../i18n';
import { invoke } from '../../../services/invoke';
import { useRemoteHostStore } from '../../../stores/remoteHostStore';
import { OnboardingHost, useOnboardingHost } from '../LaserOnboardingDialog';
import { OnboardingNewsNotice } from './OnboardingNewsNotice';

vi.mock('../../../services/invoke', () => ({ invoke: vi.fn() }));

const fingerprint = {
  key: 'serial:1a86:7523', transport: 'serial', generic_bridge: true, reply_signature: '[VER:1.1h:]',
  vendor_id: 0x1a86, product_id: 0x7523,
};
const laser = { id: 'second', brand_and_model: 'Sample Laser', fingerprint };
const news = { laser_id: laser.id, new_steps: ['read_status'], new_recording_requests: [] };

function Notice({ setup = vi.fn() }) {
  return <OnboardingHost><OnboardingNewsNotice onSetupKnownController={setup} /></OnboardingHost>;
}

function ManualLaunch() {
  const host = useOnboardingHost();
  return <button onClick={() => host.open(vi.fn())}>Manual</button>;
}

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
        case 'laser_catalog_refresh':
          return { status: 'unchanged' };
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

  it('the galvo news button opens galvo setup', async () => {
    const galvo = { id: 'galvo', brand_and_model: 'Shop galvo', fingerprint: { ...fingerprint, key: 'usb:04b4:1004' } };
    vi.mocked(invoke).mockImplementation(async (command) => {
      switch (command) {
        case 'onboarding_news':
          return [{ laser_id: galvo.id, new_steps: [], new_recording_requests: [], galvo_facts: ['fiber-range'] }];
        case 'onboarding_list_lasers':
          return [galvo];
        default:
          throw new Error(command);
      }
    });
    const setup = vi.fn();
    render(<Notice setup={setup} />);
    expect((await screen.findByRole('status')).textContent).toContain(
      'There is something new for Shop galvo in galvo laser setup. Run setup again to use it.',
    );
    fireEvent.click(screen.getByRole('button', { name: 'Open' }));
    expect(setup).toHaveBeenCalledExactlyOnceWith({ kind: 'bsl_setup' });
    // Galvo setup opens in Device Settings, not the laser setup wizard.
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(screen.queryByRole('status')).toBeNull();
  });

  it("names an unnamed galvo laser 'your galvo laser'", async () => {
    const galvo = { id: 'galvo', brand_and_model: '', fingerprint: { ...fingerprint, key: 'usb:04b4:1004' } };
    vi.mocked(invoke).mockImplementation(async (command) => {
      switch (command) {
        case 'onboarding_news':
          return [{ laser_id: galvo.id, new_steps: [], new_recording_requests: [], galvo_facts: ['fiber-range'] }];
        case 'onboarding_list_lasers':
          return [galvo];
        default:
          throw new Error(command);
      }
    });
    render(<Notice />);
    expect((await screen.findByRole('status')).textContent).toContain(
      'There is something new for your galvo laser in galvo laser setup.',
    );
  });

  it('loads news again when the laser catalog changes', async () => {
    dismissed = version;
    render(<Notice />);
    await act(async () => {});
    expect(screen.queryByRole('status')).toBeNull();
    dismissed = undefined;
    await act(async () => { window.dispatchEvent(new Event('beambench:laser-catalog-updated')); });
    expect((await screen.findByRole('status')).textContent).toContain('Sample Laser');
  });

  it('Later hides the notice on subsequent launches until the app version changes', async () => {
    const first = render(<Notice />);
    fireEvent.click(await screen.findByRole('button', { name: 'Later' }));
    await waitFor(() => expect(screen.queryByRole('status')).toBeNull());
    expect(invoke).toHaveBeenCalledWith('onboarding_dismiss_notice', {
      id: laser.id,
      appVersion: '1.0',
    });
    first.unmount();

    const second = render(<Notice />);
    await act(async () => {});
    expect(screen.queryByRole('status')).toBeNull();
    second.unmount();

    version = '1.1';
    render(<Notice />);
    expect((await screen.findByRole('status')).textContent).toContain('Sample Laser');
  });

  it('opens one notice on the matching laser without dismissing it for this version', async () => {
    vi.mocked(invoke).mockResolvedValueOnce([news, { ...news, laser_id: 'first' }]);
    render(
      <StrictMode>
        <Notice />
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

  it('preserves a manual wizard during the startup check and refuses a second launch', async () => {
    render(<OnboardingHost>
      <ManualLaunch />
      <OnboardingNewsNotice onSetupKnownController={vi.fn()} />
    </OnboardingHost>);
    const manual = screen.getByText('Manual');
    fireEvent.click(manual);
    fireEvent.click(screen.getByTestId('onboarding-network-skip-btn'));
    const field = screen.getByLabelText('Brand and model') as HTMLInputElement;
    fireEvent.change(field, { target: { value: 'In progress' } });
    await act(async () => {});
    expect(screen.queryByRole('status')).toBeNull();
    expect(field.value).toBe('In progress');
    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Open' }));
    fireEvent.click(manual);
    expect(screen.getAllByTestId('laser-onboarding-dialog')).toHaveLength(1);
    expect(screen.getByTestId('onboarding-next').textContent).toContain('Sample Laser');
    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
  });

  it('hands off the confirmed port only after the matching shared-bridge reply', async () => {
    const setup = vi.fn();
    const port = { port_name: 'COM7', vid: 0x1a86, pid: 0x7523 };
    const triage = {
      tier: 'known_transport_needs_review', summary_code: 'onboarding.triage.serial_needs_probe',
      fingerprint: { ...fingerprint, reply_signature: null }, probe_transcript: [],
      diff: { serial_ports: [port], usb_devices: [], network_interfaces: [], cameras: [] },
    };
    render(<Notice setup={setup} />);
    fireEvent.click(await screen.findByRole('button', { name: 'Open' }));
    // Let the wizard's laser catalog check finish before queueing scan replies.
    await act(async () => {});
    expect(invoke).toHaveBeenCalledWith('laser_catalog_refresh');
    expect(screen.queryByTestId('onboarding-network-skip-btn')).toBeNull();
    expect(screen.queryByTestId('onboarding-simulate-btn')).toBeNull();
    vi.mocked(invoke).mockResolvedValueOnce(0).mockResolvedValueOnce(triage).mockResolvedValueOnce({
      ...triage, tier: 'known_protocol', matched_adapter: 'grbl', fingerprint,
      summary_code: 'onboarding.triage.known_protocol',
      probe_transcript: [{ baud: 115200, outcome: 'recognized' }],
    });
    fireEvent.click(screen.getByTestId('onboarding-scan-before-btn'));
    fireEvent.click(await screen.findByTestId('onboarding-scan-after-btn'));
    const ask = await screen.findByTestId('onboarding-ask-laser-btn');
    expect(screen.queryByTestId('onboarding-next')).toBeNull();
    expect(screen.queryByTestId('onboarding-skip-probe-btn')).toBeNull();
    expect(screen.queryByRole('alert')).toBeNull();
    expect(setup).not.toHaveBeenCalled();
    fireEvent.click(ask);
    fireEvent.click(await screen.findByTestId('onboarding-setup-known-btn'));
    expect(setup).toHaveBeenCalledExactlyOnceWith({ kind: 'serial', port, baud: 115200, driver: 'grbl' });
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it('skips all local requests in remote mode', async () => {
    useRemoteHostStore.setState({ enabled: true });
    render(<Notice />);
    await act(async () => {});
    expect(invoke).not.toHaveBeenCalled();
    expect(screen.queryByRole('status')).toBeNull();
  });

  it('stops before loading laser details when remote mode is enabled during the check', async () => {
    render(<Notice />);
    await act(async () => {
      useRemoteHostStore.setState({ enabled: true });
    });
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole('status')).toBeNull();
  });

  it('leaves startup quiet if the service is unavailable', async () => {
    vi.mocked(invoke).mockRejectedValueOnce(new Error('offline'));
    render(<Notice />);
    await act(async () => {});
    expect(screen.queryByRole('status')).toBeNull();
  });

  it('does not load laser details if the release has no news', async () => {
    vi.mocked(invoke).mockResolvedValueOnce([]);
    render(<Notice />);
    await act(async () => {});
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole('status')).toBeNull();
  });

  it('ignores stale news if the laser was forgotten', async () => {
    vi.mocked(invoke).mockResolvedValueOnce([news]).mockResolvedValueOnce([]);
    render(<Notice />);
    await act(async () => {});
    expect(screen.queryByRole('status')).toBeNull();
  });
});
