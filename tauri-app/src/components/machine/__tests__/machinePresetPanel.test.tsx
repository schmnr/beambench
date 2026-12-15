import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { MachinePresetPanel } from '../MachinePresetPanel';
import { machineService } from '../../../services/machineService';
import type { MachineProfile, MachineProfilePreset } from '../../../types/machine';

vi.mock('../../../services/machineService', () => ({
  machineService: {
    getMachineProfilePresets: vi.fn(),
    getMachineProfilePresetDiff: vi.fn(),
    applyMachineProfilePreset: vi.fn(),
  },
}));
afterEach(() => { cleanup(); vi.clearAllMocks(); });

const preset = (id: string, name: string) => ({ id, name, description: `${name} description`, advisory_text: null }) as MachineProfilePreset;
const profile = { id: 'p1', name: 'Bench', preset_id: null } as unknown as MachineProfile;

function show(onGalvoSetup?: (name: string) => void) {
  vi.mocked(machineService.getMachineProfilePresets).mockResolvedValue([
    preset('acmer_p2_10w', 'ACMER P2 10W'), preset('acmer_s2_pro_36w', 'ACMER S2 Pro 36W'), preset('ortur_lm1', 'Ortur LM1'),
  ]);
  render(<MachinePresetPanel profile={profile} profileExists dirty={false} onApplied={vi.fn()} onGalvoSetup={onGalvoSetup} />);
}

const trigger = () => screen.getByTestId('machine-preset-select') as HTMLButtonElement;

/** The names in the preset list, once the presets have loaded. */
async function optionNames() {
  await waitFor(() => expect(trigger().disabled).toBe(false));
  fireEvent.click(trigger());
  const names = screen.getAllByRole('option').map((option) => option.textContent);
  fireEvent.click(trigger());
  return names;
}

async function choose(name: string) {
  await waitFor(() => expect(trigger().disabled).toBe(false));
  fireEvent.click(trigger());
  fireEvent.click(screen.getByRole('option', { name }));
}

it('lists the ACMER PM after the other ACMER machines where setup can be opened', async () => {
  show(vi.fn());
  expect(await optionNames()).toEqual(['ACMER P2 10W', 'ACMER S2 Pro 36W', 'ACMER PM', 'Ortur LM1']);
});

it('does not list the ACMER PM where no setup can be opened', async () => {
  show();
  expect(await optionNames()).toEqual(['ACMER P2 10W', 'ACMER S2 Pro 36W', 'Ortur LM1']);
});

it('opens the laser setup for the ACMER PM instead of previewing a preset', async () => {
  const onGalvoSetup = vi.fn();
  show(onGalvoSetup);
  await choose('ACMER PM');
  expect(screen.queryByTestId('machine-preset-preview')).toBeNull();
  expect(screen.queryByTestId('machine-preset-apply')).toBeNull();
  expect(screen.getByText(/^Experimental\. Fiber galvo laser with a BSL board\./)).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: 'Set up this laser' }));
  expect(onGalvoSetup).toHaveBeenCalledExactlyOnceWith('ACMER PM');
  expect(machineService.getMachineProfilePresetDiff).not.toHaveBeenCalled();
});

it('opens the laser setup even while the profile has unsaved changes', async () => {
  vi.mocked(machineService.getMachineProfilePresets).mockResolvedValue([preset('acmer_p2_10w', 'ACMER P2 10W')]);
  const onGalvoSetup = vi.fn();
  render(<MachinePresetPanel profile={profile} profileExists dirty onApplied={vi.fn()} onGalvoSetup={onGalvoSetup} />);
  await choose('ACMER PM');
  // Setup adds a new machine, so the one being edited does not need saving first.
  expect(screen.queryByText(/Save or discard/)).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: 'Set up this laser' }));
  expect(onGalvoSetup).toHaveBeenCalledTimes(1);
});
