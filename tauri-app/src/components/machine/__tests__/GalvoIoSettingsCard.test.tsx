import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { GalvoIoSettingsCard } from '../GalvoIoSettingsCard';
import { useMachineStore } from '../../../stores/machineStore';
import { machineService } from '../../../services/machineService';
import { makeMachineProfile } from '../../../test-utils/projectFixtures';
import type { MachineProfile } from '../../../types/machine';

const initialMachineState = useMachineStore.getState();

afterEach(() => {
  cleanup();
  useMachineStore.setState(initialMachineState, true);
  vi.restoreAllMocks();
});

function galvoProfile(overrides: Partial<MachineProfile> = {}): MachineProfile {
  return makeMachineProfile({
    firmware_type: 'jcz',
    galvo: {
      field_width_mm: 110,
      field_height_mm: 110,
      swap_xy: false,
      flip_x: false,
      flip_y: false,
      sources: [
        {
          id: 'source-1',
          kind: 'fiber',
          name: 'Fiber',
          max_power_percent: 100,
          frequency_khz_min: 20,
          frequency_khz_max: 100,
          default_frequency_khz: 30,
        },
      ],
      ...overrides.galvo,
    },
    ...overrides,
  });
}

function pickOption(label: string, optionLabel: string) {
  fireEvent.click(screen.getByRole('combobox', { name: label }));
  fireEvent.click(screen.getByRole('option', { name: optionLabel }));
}

describe('GalvoIoSettingsCard', () => {
  it('renders nothing for non-galvo profiles', () => {
    const profile = makeMachineProfile({ firmware_type: 'grbl', galvo: null });
    render(<GalvoIoSettingsCard profile={profile} />);
    expect(screen.queryByTestId('galvo-io-settings')).toBeNull();
  });

  it('configures start, stop, door, and done IO pins and saves them', async () => {
    const profile = galvoProfile();
    const save = vi.spyOn(machineService, 'setGalvoIoConfig').mockResolvedValue(profile);
    const loadProfiles = vi.fn().mockResolvedValue(undefined);
    useMachineStore.setState({ sessionState: 'ready', loadProfiles });
    render(<GalvoIoSettingsCard profile={profile} />);

    pickOption('Foot pedal / Start input', 'Input 2 (bit 1)');
    pickOption('Start input polarity', 'Active high');
    fireEvent.click(screen.getByTestId('galvo-io-require-full-pulse'));
    pickOption('Hardware stop input', 'Input 3 (bit 2)');
    pickOption('Door interlock input', 'Input 4 (bit 3)');
    pickOption('Job done output', 'Output 5 (bit 4)');
    const pulse = screen.getByTestId('galvo-io-done-pulse-ms');
    fireEvent.change(pulse, { target: { value: '750' } });
    fireEvent.blur(pulse);

    fireEvent.click(screen.getByTestId('galvo-io-save'));

    await waitFor(() =>
      expect(save).toHaveBeenCalledWith(profile.id, {
        start_input_bit: 1,
        start_active_high: true,
        require_full_pulse: true,
        stop_input_bit: 2,
        stop_active_high: false,
        door_input_bit: 3,
        door_active_high: false,
        done_output_bit: 4,
        done_active_high: true,
        done_pulse_ms: 750,
      }),
    );
    await waitFor(() => expect(loadProfiles).toHaveBeenCalled());
    expect(await screen.findByText('IO settings saved.')).toBeTruthy();
  });

  it('populates pin and active polarity via one-click Detect pin', async () => {
    const profile = galvoProfile();
    const detect = vi.spyOn(machineService, 'detectGalvoInputPin').mockResolvedValue({
      bit: 5,
      active_high: true,
      baseline_mask: 0,
      triggered_mask: 1 << 5,
    });
    useMachineStore.setState({ sessionState: 'ready' });
    render(<GalvoIoSettingsCard profile={profile} />);

    fireEvent.click(screen.getByTestId('galvo-io-detect-start'));

    await waitFor(() => expect(detect).toHaveBeenCalledOnce());
    await waitFor(() => {
      expect(screen.getByRole('combobox', { name: 'Foot pedal / Start input' }).textContent).toContain(
        'Input 6 (bit 5)',
      );
    });
    expect(screen.getByRole('combobox', { name: 'Start input polarity' }).textContent).toContain(
      'Active high',
    );
    expect(screen.getByTestId('galvo-io-detect-status').textContent).toContain('Input 6');
  });

  it('preserves BSL G3 factory cover_input_bit instead of showing a duplicate door selector', () => {
    const profile = galvoProfile({
      firmware_type: 'bsl',
      galvo: {
        field_width_mm: 110,
        field_height_mm: 110,
        swap_xy: false,
        flip_x: false,
        flip_y: false,
        cover_input_bit: 7,
        cover_alarm_high: false,
        sources: [],
      },
    });
    useMachineStore.setState({ sessionState: 'disconnected' });
    render(<GalvoIoSettingsCard profile={profile} />);

    expect(screen.getByTestId('galvo-io-bsl-cover-managed').textContent).toContain('Input 8');
    expect(screen.queryByRole('combobox', { name: 'Door interlock input' })).toBeNull();
    // Detect buttons are disabled while disconnected.
    expect((screen.getByTestId('galvo-io-detect-start') as HTMLButtonElement).disabled).toBe(true);
  });

  it('does not offer generic stop or door detection on BSL without a factory pin', () => {
    render(<GalvoIoSettingsCard profile={galvoProfile({ firmware_type: 'bsl' })} />);
    expect(screen.queryByTestId('galvo-io-detect-stop')).toBeNull();
    expect(screen.queryByTestId('galvo-io-detect-door')).toBeNull();
    expect(screen.getByTestId('galvo-io-detect-start')).toBeTruthy();
  });

  it('omits reserved JCZ output bit 0 from Job done output options', () => {
    const profile = galvoProfile({ firmware_type: 'jcz' });
    render(<GalvoIoSettingsCard profile={profile} />);
    fireEvent.click(screen.getByRole('combobox', { name: 'Job done output' }));
    const labels = screen.getAllByRole('option').map((o) => o.textContent);
    expect(labels).not.toContain('Output 1 (bit 0)');
    expect(labels).toContain('Output 2 (bit 1)');
    expect(labels).toContain('Output 16 (bit 15)');
    expect(labels).not.toContain('Output 17 (bit 16)');
  });
});
