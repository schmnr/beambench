import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { G3ImportedValues, G3Setup } from '../G3Setup';
import { machineService } from '../../../services/machineService';
import { useMachineStore } from '../../../stores/machineStore';
import type { G3SetupCandidates, G3SetupDraft, MachineProfile } from '../../../types/machine';

vi.mock('../../../services/machineService', () => ({
  machineService: {
    discoverG3Setup: vi.fn(), inspectG3Import: vi.fn(), inspectG3Library: vi.fn(),
    applyG3Import: vi.fn(), addBasicG3: vi.fn(), pickFolder: vi.fn(), readG3FromBoard: vi.fn(),
  },
}));
const adoptG3Machine = vi.fn().mockResolvedValue(undefined);
const onClose = vi.fn();
afterEach(() => { cleanup(); vi.clearAllMocks(); });

const saved = { id: 'new-profile', name: 'Gweike G3' } as MachineProfile;
const nothing: G3SetupCandidates = {
  import_supported: false, board_read_supported: false, jobs_supported: false, parameter_roots: [], library_dirs: [],
};
// Made-up values. No real machine's settings appear in tests.
const draft: G3SetupDraft = {
  schema_version: 1,
  galvo: {
    field_width_mm: 110, field_height_mm: 110, swap_xy: false, flip_x: false, flip_y: false,
    cover_input_bit: 7, cover_alarm_high: false, g3_z_axis_index: 1, g3_lift_half_mm_pulses: -3200,
    g3_source_selector: { output_bit: 4, active_high: true },
    sources: [
      { id: 'fiber', name: 'Fiber', kind: 'fiber', frequency_khz_min: 1, frequency_khz_max: 4000,
        fiber_power_map_percent: [0, 10, 20, 30, 40, 50, 60, 70, 80, 90, 100] },
      { id: 'diode', name: 'Diode', kind: 'diode', frequency_khz_min: 20, frequency_khz_max: 100 },
    ],
  },
  area: { red: {}, blue: {} },
  library_dir: null,
  provenance: [],
  unresolved: ['sources.diode.frequency_khz_max'],
  warnings: ['A made-up warning from the reader.'],
};

function show(candidates: G3SetupCandidates) {
  vi.mocked(machineService.discoverG3Setup).mockResolvedValue(candidates);
  useMachineStore.setState({ adoptG3Machine });
  render(<G3Setup onClose={onClose} />);
}

it('adds a named status-only G3 where this computer cannot import or run jobs', async () => {
  vi.mocked(machineService.addBasicG3).mockResolvedValue(saved);
  show(nothing);
  expect(screen.getByRole('status').textContent).toBe('Looking on this computer...');
  expect(await screen.findByText(/connect to the G3 for status only/)).toBeTruthy();
  // No controller library row where jobs cannot run.
  expect(screen.queryByText('Controller library')).toBeNull();
  fireEvent.change(screen.getByLabelText('Name'), { target: { value: 'Bench G3' } });
  fireEvent.click(screen.getByRole('button', { name: 'Add Gweike G3 (status only)' }));
  await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  expect(machineService.addBasicG3).toHaveBeenCalledExactlyOnceWith('Bench G3', null, false);
  expect(adoptG3Machine).toHaveBeenCalledExactlyOnceWith(saved);
  expect(machineService.applyG3Import).not.toHaveBeenCalled();
});

it('saves another laser with the same board as one, under its own suggested name', async () => {
  vi.mocked(machineService.addBasicG3).mockResolvedValue(saved);
  show(nothing);
  const other = await screen.findByRole('checkbox', { name: 'This is a different laser with the same board (Experimental)' });
  expect(screen.queryByText(/has been run on a Gweike G3 only/)).toBeNull();
  fireEvent.click(other);
  expect(screen.getByText(/has been run on a Gweike G3 only.*use Help > Report a Bug\./)).toBeTruthy();
  expect((screen.getByLabelText('Name') as HTMLInputElement).value).toBe('BSL galvo laser');
  // Unticking it brings the G3 back, name included.
  fireEvent.click(other);
  expect((screen.getByLabelText('Name') as HTMLInputElement).value).toBe('Gweike G3');
  fireEvent.click(other);
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  expect(machineService.addBasicG3).toHaveBeenCalledExactlyOnceWith('BSL galvo laser', null, true);
});

it('keeps a name the owner typed when the laser choice changes', async () => {
  show(nothing);
  const other = await screen.findByRole('checkbox', { name: /different laser/ });
  fireEvent.change(screen.getByLabelText('Name'), { target: { value: 'Shop laser' } });
  fireEvent.click(other);
  expect((screen.getByLabelText('Name') as HTMLInputElement).value).toBe('Shop laser');
});

it('offers the controller library folder where jobs can run and saves the chosen one', async () => {
  vi.mocked(machineService.addBasicG3).mockResolvedValue(saved);
  vi.mocked(machineService.pickFolder).mockResolvedValue('C:\\library');
  vi.mocked(machineService.inspectG3Library).mockResolvedValue({ dir: 'C:\\library', sha256: 'abc' });
  show({ ...nothing, jobs_supported: true });
  expect(await screen.findByText(/not available in this version yet/)).toBeTruthy();
  // Windows also reaches the G3 directly over USB.
  expect(screen.getByText(/^Optional\. Without it Beam Bench talks to the G3 directly over USB/)).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: 'Choose folder...' }));
  expect(await screen.findByText('C:\\library')).toBeTruthy();
  expect(screen.queryByText(/^Optional\./)).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: 'Add Gweike G3' }));
  await waitFor(() => expect(machineService.addBasicG3).toHaveBeenCalledExactlyOnceWith('Gweike G3', 'C:\\library', false));
});

it('shows what it read from the laser and saves it as a machine', async () => {
  vi.mocked(machineService.inspectG3Import).mockResolvedValue(draft);
  vi.mocked(machineService.applyG3Import).mockResolvedValue(saved);
  show({
    import_supported: true, board_read_supported: false, jobs_supported: true,
    parameter_roots: [{ dir: 'C:\\settings', modified: null, sources: ['fiber', 'diode'] }],
    library_dirs: [{ dir: 'C:\\library', sha256: 'abc' }],
  });
  const values = await screen.findByTestId('g3-setup-values');
  expect(machineService.inspectG3Import).toHaveBeenCalledExactlyOnceWith('C:\\settings', 'C:\\library');
  expect(values.textContent).toContain('Lens field110 x 110 mm');
  expect(values.textContent).toContain('Lens correctionFound');
  // This made-up draft has no height table for autofocus.
  expect(values.textContent).toContain('Autofocus height tableNot found');
  expect(values.textContent).toContain('Fiber1 to 4,000 kHz, power curve found');
  expect(values.textContent).toContain('Diode20 to 100 kHz');
  expect(values.textContent).toContain('LiftFound');
  // Ports are numbered from one, as on the machine's own labels.
  expect(values.textContent).toContain('Door inputInput 8');
  expect(values.textContent).toContain('Source switchOutput 5');
  expect(screen.getByText('sources.diode.frequency_khz_max')).toBeTruthy();
  expect(screen.getByText('A made-up warning from the reader.')).toBeTruthy();
  expect(screen.getByText('C:\\library')).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  expect(machineService.applyG3Import).toHaveBeenCalledExactlyOnceWith(
    { ...draft, library_dir: 'C:\\library' }, 'Gweike G3', false);
  expect(machineService.addBasicG3).not.toHaveBeenCalled();
});

it('treats settings with one laser source as another laser and saves them as one', async () => {
  // Made-up: a fiber-only laser. Every G3 has two sources.
  const single: G3SetupDraft = {
    ...draft,
    galvo: {
      ...draft.galvo, cover_input_bit: undefined, g3_source_selector: undefined, cover_check_disabled: true,
      sources: [draft.galvo.sources[0]],
    },
    area: { red: {} },
    unresolved: [],
    findings: ['lcsparam.cfg: 1 source record(s), laser type 3'],
  };
  vi.mocked(machineService.inspectG3Import).mockResolvedValue(single);
  vi.mocked(machineService.applyG3Import).mockResolvedValue(saved);
  show({
    import_supported: true, board_read_supported: false, jobs_supported: false,
    parameter_roots: [{ dir: '/Applications/Made Up.app', modified: null, sources: ['fiber', 'diode'] }],
    library_dirs: [],
  });
  const values = await screen.findByTestId('g3-setup-values');
  expect(values.textContent).toContain('Fiber1 to 4,000 kHz, power curve found');
  expect(values.textContent).not.toContain('Diode');
  expect(values.textContent).toContain('Door inputNot found');
  expect(values.textContent).toContain('Source switchNot found');
  // The choice is made by what was read, and the owner is told what to expect.
  const other = screen.getByRole('checkbox', { name: 'This is a different laser with the same board (Experimental)' }) as HTMLInputElement;
  expect(other.checked).toBe(true);
  expect(other.disabled).toBe(true);
  expect(screen.getByText(/has been run on a Gweike G3 only/)).toBeTruthy();
  await waitFor(() => expect((screen.getByLabelText('Name') as HTMLInputElement).value).toBe('BSL galvo laser'));
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  expect(machineService.applyG3Import).toHaveBeenCalledExactlyOnceWith(
    { ...single, library_dir: null }, 'BSL galvo laser', true);
});

it('asks which settings to read when it finds more than one set', async () => {
  vi.mocked(machineService.inspectG3Import).mockResolvedValue(draft);
  show({
    ...nothing, import_supported: true,
    parameter_roots: [
      { dir: '/first', modified: null, sources: [] }, { dir: '/second', modified: null, sources: [] },
    ],
  });
  expect(await screen.findByText(/More than one set of laser settings/)).toBeTruthy();
  expect(machineService.inspectG3Import).not.toHaveBeenCalled();
  // Nothing can be saved until one is chosen.
  expect((screen.getByRole('button', { name: 'Add Gweike G3 (status only)' }) as HTMLButtonElement).disabled).toBe(true);
  fireEvent.click(screen.getByRole('button', { name: '/second' }));
  expect(await screen.findByTestId('g3-setup-values')).toBeTruthy();
  expect(machineService.inspectG3Import).toHaveBeenCalledExactlyOnceWith('/second', null);
});

it('still adds a laser whose settings could not be read', async () => {
  vi.mocked(machineService.inspectG3Import).mockRejectedValue(new Error('Unsupported laser mode 1.'));
  vi.mocked(machineService.addBasicG3).mockResolvedValue(saved);
  show({ ...nothing, import_supported: true, parameter_roots: [{ dir: '/only', modified: null, sources: [] }] });
  expect((await screen.findByRole('alert')).textContent).toBe('Unsupported laser mode 1.');
  expect(screen.getByText(/could not be read.*add the laser now with standard values/)).toBeTruthy();
  fireEvent.click(screen.getByRole('checkbox', { name: 'This is a different laser with the same board (Experimental)' }));
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  expect(machineService.addBasicG3).toHaveBeenCalledExactlyOnceWith('BSL galvo laser', null, true);
  expect(machineService.applyG3Import).not.toHaveBeenCalled();
});

it('offers the settings again when reading them failed', async () => {
  vi.mocked(machineService.inspectG3Import).mockRejectedValueOnce(new Error('Reading the settings failed'));
  show({ ...nothing, import_supported: true, parameter_roots: [{ dir: '/only', modified: null, sources: [] }] });
  expect((await screen.findByRole('alert')).textContent).toBe('Reading the settings failed');
  expect(screen.queryByText(/More than one set/)).toBeNull();
  vi.mocked(machineService.inspectG3Import).mockResolvedValue(draft);
  fireEvent.click(screen.getByRole('button', { name: '/only' }));
  expect(await screen.findByTestId('g3-setup-values')).toBeTruthy();
  expect(screen.queryByRole('alert')).toBeNull();
});

it('lets a folder be chosen when no settings are found, and can still add a G3', async () => {
  vi.mocked(machineService.pickFolder).mockResolvedValue('/chosen');
  vi.mocked(machineService.inspectG3Import).mockResolvedValue(draft);
  show({ ...nothing, import_supported: true });
  expect(await screen.findByText(/could not find your laser's settings/)).toBeTruthy();
  expect((screen.getByRole('button', { name: 'Add Gweike G3 (status only)' }) as HTMLButtonElement).disabled).toBe(false);
  fireEvent.click(screen.getByRole('button', { name: 'Choose folder...' }));
  expect(await screen.findByTestId('g3-setup-values')).toBeTruthy();
  expect(machineService.inspectG3Import).toHaveBeenCalledExactlyOnceWith('/chosen', null);
});

it('shows why saving failed and stays open', async () => {
  vi.mocked(machineService.addBasicG3).mockRejectedValue(new Error('Failed to persist the G3 machine profile'));
  show(nothing);
  fireEvent.click(await screen.findByRole('button', { name: 'Add Gweike G3 (status only)' }));
  expect((await screen.findByRole('alert')).textContent).toBe('Failed to persist the G3 machine profile');
  expect(onClose).not.toHaveBeenCalled();
  expect(adoptG3Machine).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
  expect(onClose).toHaveBeenCalledTimes(1);
});

it('lists where imported values came from', () => {
  render(<G3ImportedValues record={{
    schema_version: 1, imported_at: '2026-12-09T10:00:00Z',
    provenance: [{ field: 'g3_lift_half_mm_pulses', file: 'made-up.cfg', key: 'lift.step', units: 'pulses', kind: 'derived' }],
    unresolved: ['sources.diode.frequency_khz_max'],
  }} />);
  expect(screen.getByText('Imported values')).toBeTruthy();
  expect(screen.getByText('g3_lift_half_mm_pulses')).toBeTruthy();
  expect(screen.getByText('made-up.cfg, lift.step (pulses), calculated')).toBeTruthy();
  expect(screen.getByText('sources.diode.frequency_khz_max')).toBeTruthy();
});

it('reads the settings from the laser itself where this computer can', async () => {
  vi.mocked(machineService.readG3FromBoard).mockResolvedValue(draft);
  vi.mocked(machineService.applyG3Import).mockResolvedValue(saved);
  show({ ...nothing, board_read_supported: true });
  fireEvent.click(await screen.findByRole('button', { name: 'Read from the laser' }));
  expect(await screen.findByText('A made-up warning from the reader.')).toBeTruthy();
  expect(machineService.readG3FromBoard).toHaveBeenCalledTimes(1);
  // Without lens maps this computer cannot run its jobs yet. Say so plainly.
  expect(screen.getByText(/Jobs on a laser set up this way/)).toBeTruthy();
  // Not the message for a computer that cannot read the laser.
  expect(screen.queryByText(/status only/)).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await waitFor(() => expect(machineService.applyG3Import).toHaveBeenCalledTimes(1));
});

it('on Windows calls the library optional once the laser read gives lens maps', async () => {
  const mapped = { ...draft, area: { red: { lens_map: {} }, blue: { lens_map: {} } } } as G3SetupDraft;
  vi.mocked(machineService.readG3FromBoard).mockResolvedValue(mapped);
  show({ ...nothing, board_read_supported: true, jobs_supported: true });
  fireEvent.click(await screen.findByRole('button', { name: 'Read from the laser' }));
  expect(await screen.findByText(/^Optional\. Without it Beam Bench talks to the G3 directly over USB/)).toBeTruthy();
  expect(screen.queryByText(/cannot run jobs on this PC/)).toBeNull();
});

it('on Windows says jobs need the library when the laser read gives no lens maps', async () => {
  vi.mocked(machineService.readG3FromBoard).mockResolvedValue(draft);
  show({ ...nothing, board_read_supported: true, jobs_supported: true });
  fireEvent.click(await screen.findByRole('button', { name: 'Read from the laser' }));
  expect(await screen.findByText(/cannot run jobs on this PC yet/)).toBeTruthy();
  expect(screen.queryByText(/^Optional\./)).toBeNull();
});

it('offers no laser read where this computer cannot do one', async () => {
  show(nothing);
  expect(await screen.findByText(/connect to the G3 for status only/)).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Read from the laser' })).toBeNull();
});

it('says why the laser could not be read and still lets it be added', async () => {
  vi.mocked(machineService.readG3FromBoard).mockRejectedValue('No G3 controller is connected over USB.');
  vi.mocked(machineService.addBasicG3).mockResolvedValue(saved);
  show({ ...nothing, board_read_supported: true });
  fireEvent.click(await screen.findByRole('button', { name: 'Read from the laser' }));
  expect((await screen.findByRole('alert')).textContent).toContain('No G3 controller is connected over USB.');
  // Try again, or add it with standard values.
  expect(screen.getByRole('button', { name: 'Read from the laser' })).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: 'Add Gweike G3 (status only)' }));
  await waitFor(() => expect(machineService.addBasicG3).toHaveBeenCalledTimes(1));
});

it('does not send a laser owner without its software to that software', async () => {
  show({ ...nothing, import_supported: true, board_read_supported: true });
  expect(await screen.findByRole('button', { name: 'Read from the laser' })).toBeTruthy();
  expect(screen.queryByText(/Open the software that came with your laser/)).toBeNull();
});
