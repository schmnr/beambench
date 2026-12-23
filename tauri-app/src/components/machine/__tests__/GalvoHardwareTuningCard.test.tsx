import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import '../../../i18n';
import { GalvoHardwareTuningCard } from '../GalvoHardwareTuningCard';
import { useMachineStore } from '../../../stores/machineStore';
import { machineService } from '../../../services/machineService';
import { makeMachineProfile } from '../../../test-utils/projectFixtures';

const initialMachineState = useMachineStore.getState();

afterEach(() => {
  cleanup();
  useMachineStore.setState(initialMachineState, true);
  vi.restoreAllMocks();
});

function jczProfile(kind: 'fiber' | 'co2' | 'uv' = 'fiber') {
  return makeMachineProfile({
    firmware_type: 'jcz',
    galvo: {
      field_width_mm: 110,
      field_height_mm: 110,
      swap_xy: false,
      flip_x: false,
      flip_y: false,
      pointer_offset_x_mm: 1.5,
      pointer_offset_y_mm: -0.5,
      pointer_scale_x_pct: 100,
      pointer_scale_y_pct: 100,
      pointer_port_bit: 8,
      open_mo_delay_us: 8000,
      standby_frequency_khz: 5,
      standby_pulse_width_us: 2,
      first_pulse_killer_us: 200,
      mo_only_when_running: false,
      sources: [
        {
          id: 'source-1',
          name: kind.toUpperCase(),
          kind,
          max_power_percent: 100,
          frequency_khz_min: 20,
          frequency_khz_max: 100,
          default_frequency_khz: 30,
          pulse_widths_ns: [],
        },
      ],
    },
  });
}

function bslProfile() {
  return makeMachineProfile({
    firmware_type: 'bsl',
    galvo: {
      field_width_mm: 110,
      field_height_mm: 110,
      swap_xy: false,
      flip_x: false,
      flip_y: false,
      pointer_offset_x_mm: 0,
      pointer_offset_y_mm: 0,
      pointer_scale_x_pct: 100,
      pointer_scale_y_pct: 100,
      sources: [
        {
          id: 'fiber',
          name: 'Fiber',
          kind: 'fiber',
          max_power_percent: 100,
          frequency_khz_min: 20,
          frequency_khz_max: 100,
          default_frequency_khz: 30,
          pulse_widths_ns: [100, 200],
        },
      ],
    },
  });
}

function setSpinbutton(name: string, value: string) {
  const field = screen.getByRole('spinbutton', { name });
  fireEvent.change(field, { target: { value } });
  fireEvent.blur(field);
}

describe('GalvoHardwareTuningCard', () => {
  it('saves pointer offset (±25 mm) and scale (50-150%) for JCZ and BSL profiles', async () => {
    const profile = jczProfile('fiber');
    const savePointer = vi.spyOn(machineService, 'setGalvoPointer').mockResolvedValue(profile);
    const loadProfiles = vi.fn().mockResolvedValue(undefined);
    useMachineStore.setState({ sessionState: 'disconnected', loadProfiles });

    render(<GalvoHardwareTuningCard profile={profile} bsl={false} jcz={true} />);

    setSpinbutton('Pointer offset X (mm)', '12.5');
    setSpinbutton('Pointer offset Y (mm)', '-18');
    setSpinbutton('Pointer scale X (%)', '98.5');
    setSpinbutton('Pointer scale Y (%)', '102.5');
    fireEvent.click(screen.getByRole('button', { name: 'Save pointer' }));

    await waitFor(() =>
      expect(savePointer).toHaveBeenCalledWith(profile.id, [12.5, -18], [98.5, 102.5]),
    );
    await waitFor(() => expect(loadProfiles).toHaveBeenCalled());
  });

  it('saves JCZ hardware parameters and hides JCZ-only controls on BSL profiles', async () => {
    const jcz = jczProfile('fiber');
    const saveHw = vi.spyOn(machineService, 'setJczHardwareParams').mockResolvedValue(jcz);
    const loadProfiles = vi.fn().mockResolvedValue(undefined);
    useMachineStore.setState({ sessionState: 'disconnected', loadProfiles });

    const { rerender } = render(<GalvoHardwareTuningCard profile={jcz} bsl={false} jcz={true} />);
    expect(screen.getByTestId('jcz-hardware-params-section')).toBeTruthy();

    setSpinbutton('Pointer output port bit (1–15)', '10');
    setSpinbutton('Open MO delay (µs)', '6000');
    setSpinbutton('First pulse killer (µs)', '180');
    fireEvent.click(screen.getByRole('checkbox', { name: 'Close master oscillator while paused' }));
    fireEvent.click(screen.getByRole('button', { name: 'Save JCZ parameters' }));

    await waitFor(() =>
      expect(saveHw).toHaveBeenCalledWith(jcz.id, {
        pointer_port_bit: 10,
        open_mo_delay_us: 6000,
        standby_frequency_khz: 5,
        standby_pulse_width_us: 2,
        first_pulse_killer_us: 180,
        mo_only_when_running: true,
      }),
    );

    rerender(<GalvoHardwareTuningCard profile={bslProfile()} bsl={true} jcz={false} />);
    expect(screen.queryByTestId('jcz-hardware-params-section')).toBeNull();
    expect(screen.getByTestId('galvo-pointer-section')).toBeTruthy();
    expect(screen.getByTestId('galvo-timing-section')).toBeTruthy();
  });

  it('applies JPT MOPA source brand preset to both source limits and JCZ hardware params', async () => {
    const profile = jczProfile('fiber');
    const saveLimits = vi.spyOn(machineService, 'setGalvoSourceLimits').mockResolvedValue(profile);
    const saveHw = vi.spyOn(machineService, 'setJczHardwareParams').mockResolvedValue(profile);
    const loadProfiles = vi.fn().mockResolvedValue(undefined);
    useMachineStore.setState({ sessionState: 'disconnected', loadProfiles });

    render(<GalvoHardwareTuningCard profile={profile} bsl={false} jcz={true} />);
    fireEvent.click(screen.getByRole('button', { name: 'Apply preset' }));

    await waitFor(() =>
      expect(saveLimits).toHaveBeenCalledWith(profile.id, [
        expect.objectContaining({
          id: 'source-1',
          frequency_khz_min: 1,
          frequency_khz_max: 4000,
          default_frequency_khz: 40,
          adjustable_pulse_width: true,
        }),
      ]),
    );
    await waitFor(() =>
      expect(saveHw).toHaveBeenCalledWith(
        profile.id,
        expect.objectContaining({
          open_mo_delay_us: 8000,
          first_pulse_killer_us: 200,
          mo_only_when_running: true,
        }),
      ),
    );
    expect(await screen.findByText('Source preset applied.')).toBeTruthy();
  });

  it('opens the Guided Alignment Wizard for both JCZ and BSL galvo profiles', async () => {
    const { rerender } = render(
      <GalvoHardwareTuningCard profile={jczProfile('fiber')} bsl={false} jcz={true} />,
    );
    fireEvent.click(screen.getByTestId('galvo-red-dot-wizard-button'));
    expect(screen.getByTestId('galvo-red-dot-wizard')).toBeTruthy();
    fireEvent.click(screen.getByTestId('red-dot-wizard-cancel'));
    await waitFor(() => expect(screen.queryByTestId('galvo-red-dot-wizard')).toBeNull());

    rerender(<GalvoHardwareTuningCard profile={bslProfile()} bsl={true} jcz={false} />);
    fireEvent.click(screen.getByTestId('galvo-red-dot-wizard-button'));
    expect(screen.getByTestId('galvo-red-dot-wizard')).toBeTruthy();
  });

  it('renders nothing for non-galvo or non-JCZ/BSL profiles', () => {
    const { container } = render(
      <GalvoHardwareTuningCard profile={makeMachineProfile()} bsl={false} jcz={false} />,
    );
    expect(container.firstChild).toBeNull();
  });
});
