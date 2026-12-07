import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { GalvoSourceLimits } from '../GalvoSourceLimits';
import { useMachineStore } from '../../../stores/machineStore';
import { machineService } from '../../../services/machineService';
import { makeMachineProfile } from '../../../test-utils/projectFixtures';

const initialMachineState = useMachineStore.getState();

afterEach(() => {
  cleanup();
  useMachineStore.setState(initialMachineState, true);
  vi.restoreAllMocks();
});

function profileWith(kind: 'fiber' | 'co2', pulseWidths: number[] = []) {
  return makeMachineProfile({
    galvo: {
      field_width_mm: 110, field_height_mm: 110, swap_xy: false, flip_x: false, flip_y: false,
      sources: [{
        id: 'source-1', kind, name: kind === 'fiber' ? 'Fiber' : 'CO2', max_power_percent: 100,
        frequency_khz_min: 20, frequency_khz_max: 100, default_frequency_khz: 30,
        pulse_widths_ns: pulseWidths,
      }],
    },
  });
}

function setField(name: string, value: string) {
  const field = screen.getByRole('spinbutton', { name });
  fireEvent.change(field, { target: { value } });
  fireEvent.blur(field);
}

describe('GalvoSourceLimits', () => {
  it('saves edited limits for the source and reloads the profiles', async () => {
    const profile = profileWith('fiber');
    const save = vi.spyOn(machineService, 'setGalvoSourceLimits').mockResolvedValue(profile);
    const loadProfiles = vi.fn().mockResolvedValue(undefined);
    useMachineStore.setState({ sessionState: 'disconnected', loadProfiles });
    render(<GalvoSourceLimits profile={profile} />);

    setField('Maximum power (%)', '80');
    setField('Minimum frequency (kHz)', '25');
    setField('Maximum frequency (kHz)', '60');
    setField('Default frequency (kHz)', '40');
    fireEvent.click(screen.getByRole('checkbox', { name: 'MOPA source with adjustable pulse width' }));
    fireEvent.click(screen.getByRole('button', { name: 'Save source limits' }));

    await waitFor(() => expect(save).toHaveBeenCalledWith(profile.id, [{
      id: 'source-1',
      max_power_percent: 80,
      frequency_khz_min: 25,
      frequency_khz_max: 60,
      default_frequency_khz: 40,
      adjustable_pulse_width: true,
    }]));
    await waitFor(() => expect(loadProfiles).toHaveBeenCalled());
    expect(await screen.findByText('Source limits saved.')).toBeTruthy();
  });

  it('starts from the stored limits, including an adjustable pulse width', () => {
    render(<GalvoSourceLimits profile={profileWith('fiber', [4, 100])} />);
    const mopa = screen.getByRole('checkbox', {
      name: 'MOPA source with adjustable pulse width',
    }) as HTMLInputElement;
    expect(mopa.checked).toBe(true);
    expect((screen.getByRole('spinbutton', { name: 'Default frequency (kHz)' }) as HTMLInputElement).value).toBe('30');
  });

  it('offers no pulse width option for a source that is not a fiber', () => {
    render(<GalvoSourceLimits profile={profileWith('co2')} />);
    expect(screen.queryByRole('checkbox', { name: 'MOPA source with adjustable pulse width' })).toBeNull();
  });

  it('shows the reason when the limits are refused and keeps the edits', async () => {
    const profile = profileWith('fiber');
    vi.spyOn(machineService, 'setGalvoSourceLimits').mockRejectedValue(
      new Error('the frequency range is not valid'),
    );
    useMachineStore.setState({ sessionState: 'disconnected' });
    render(<GalvoSourceLimits profile={profile} />);
    setField('Maximum power (%)', '70');
    fireEvent.click(screen.getByRole('button', { name: 'Save source limits' }));
    expect((await screen.findByRole('alert')).textContent).toContain('the frequency range is not valid');
    expect((screen.getByRole('spinbutton', { name: 'Maximum power (%)' }) as HTMLInputElement).value).toBe('70');
  });

  it('cannot be saved while a machine is connected', () => {
    useMachineStore.setState({ sessionState: 'ready' });
    render(<GalvoSourceLimits profile={profileWith('fiber')} />);
    expect((screen.getByRole('button', { name: 'Save source limits' }) as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByText('Disconnect from the machine to change these limits.')).toBeTruthy();
  });
});
