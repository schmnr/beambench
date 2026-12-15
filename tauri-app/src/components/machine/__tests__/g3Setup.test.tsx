import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { G3ImportedValues, G3Setup } from '../G3Setup';
import { machineService } from '../../../services/machineService';
import { useMachineStore } from '../../../stores/machineStore';
import type { G3SetupCandidates, G3SetupDraft, MachineProfile } from '../../../types/machine';

vi.mock('../../../services/machineService', () => ({
  machineService: {
    discoverG3Setup: vi.fn(), inspectG3Import: vi.fn(),
    applyG3Import: vi.fn(), addBasicG3: vi.fn(), pickFolder: vi.fn(), readG3FromBoard: vi.fn(),
  },
}));
const adoptG3Machine = vi.fn().mockResolvedValue(undefined);
const onClose = vi.fn();
afterEach(() => { cleanup(); vi.clearAllMocks(); });

const saved = { id: 'new-profile', name: 'Gweike G3' } as MachineProfile;
const nothing: G3SetupCandidates = {
  import_supported: false, board_read_supported: false, parameter_roots: [],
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
  provenance: [],
  unresolved: ['sources.diode.frequency_khz_max'],
  warnings: ['A made-up warning from the reader.'],
};

function show(candidates: G3SetupCandidates, presetName?: string) {
  vi.mocked(machineService.discoverG3Setup).mockResolvedValue(candidates);
  useMachineStore.setState({ adoptG3Machine });
  render(<G3Setup onClose={onClose} presetName={presetName} />);
}

const nameValue = () => (screen.getByLabelText('Name') as HTMLInputElement).value;

it('adds a named status-only laser where this computer cannot import or run jobs', async () => {
  vi.mocked(machineService.addBasicG3).mockResolvedValue(saved);
  show(nothing);
  expect(screen.getByRole('heading', { name: 'Set up galvo laser' })).toBeTruthy();
  expect(screen.getByRole('status').textContent).toBe('Looking on this computer...');
  expect(await screen.findByText(/connect to the G3 for status only/)).toBeTruthy();
  fireEvent.change(screen.getByLabelText('Name'), { target: { value: 'Bench G3' } });
  fireEvent.click(screen.getByRole('button', { name: 'Add laser (status only)' }));
  await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  expect(machineService.addBasicG3).toHaveBeenCalledExactlyOnceWith('Bench G3', false);
  expect(adoptG3Machine).toHaveBeenCalledExactlyOnceWith(saved);
  expect(machineService.applyG3Import).not.toHaveBeenCalled();
});

it('asks no question about which laser this is', async () => {
  show(nothing);
  expect(await screen.findByLabelText('Name')).toBeTruthy();
  expect(screen.queryByRole('checkbox')).toBeNull();
  expect(screen.queryByText(/has been run on a Gweike G3 only/)).toBeNull();
  expect(nameValue()).toBe('Galvo laser');
});

it('saves a laser chosen from the presets as another laser, under that name', async () => {
  vi.mocked(machineService.addBasicG3).mockResolvedValue(saved);
  show(nothing, 'ACMER PM');
  expect(await screen.findByText(/has been run on a Gweike G3 only.*use Help > Report a Bug\./)).toBeTruthy();
  expect(nameValue()).toBe('ACMER PM');
  fireEvent.click(screen.getByRole('button', { name: 'Add laser (status only)' }));
  await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  expect(machineService.addBasicG3).toHaveBeenCalledExactlyOnceWith('ACMER PM', true);
});

it('keeps the preset name and saves another laser even when the settings have two sources', async () => {
  vi.mocked(machineService.readG3FromBoard).mockResolvedValue(draft);
  vi.mocked(machineService.applyG3Import).mockResolvedValue(saved);
  show({ ...nothing, board_read_supported: true }, 'ACMER PM');
  expect(await screen.findByTestId('g3-setup-values')).toBeTruthy();
  expect(nameValue()).toBe('ACMER PM');
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  expect(machineService.applyG3Import).toHaveBeenCalledExactlyOnceWith(draft, 'ACMER PM', true);
});

it('saves a laser whose board is not a G3 board as another laser, even with two sources', async () => {
  vi.mocked(machineService.readG3FromBoard).mockResolvedValue(draft);
  vi.mocked(machineService.applyG3Import).mockResolvedValue(saved);
  show({ ...nothing, board_read_supported: true, other_board: true });
  expect(await screen.findByTestId('g3-setup-values')).toBeTruthy();
  expect(screen.getByText(/has been run on a Gweike G3 only/)).toBeTruthy();
  expect(nameValue()).toBe('Galvo laser');
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  expect(machineService.applyG3Import).toHaveBeenCalledExactlyOnceWith(draft, 'Galvo laser', true);
});

it('adds a laser whose board is not a G3 board as another laser when it cannot be read', async () => {
  vi.mocked(machineService.readG3FromBoard).mockRejectedValue('Reading the laser failed.');
  vi.mocked(machineService.addBasicG3).mockResolvedValue(saved);
  show({ ...nothing, board_read_supported: true, other_board: true });
  fireEvent.click(await screen.findByRole('button', { name: 'Add laser (status only)' }));
  await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  expect(machineService.addBasicG3).toHaveBeenCalledExactlyOnceWith('Galvo laser', true);
});

it('keeps a name the owner typed while the laser was being read', async () => {
  let finish: (value: G3SetupDraft) => void = () => {};
  vi.mocked(machineService.readG3FromBoard).mockReturnValue(new Promise((resolve) => { finish = resolve; }));
  show({ ...nothing, board_read_supported: true });
  fireEvent.change(await screen.findByLabelText('Name'), { target: { value: 'Shop laser' } });
  finish(draft);
  expect(await screen.findByTestId('g3-setup-values')).toBeTruthy();
  expect(nameValue()).toBe('Shop laser');
});

it('shows what it read from the laser and saves it as a machine', async () => {
  vi.mocked(machineService.inspectG3Import).mockResolvedValue(draft);
  vi.mocked(machineService.applyG3Import).mockResolvedValue(saved);
  show({
    import_supported: true, board_read_supported: false,
    parameter_roots: [{ dir: 'C:\\settings', modified: null, sources: ['fiber', 'diode'] }],
  });
  const values = await screen.findByTestId('g3-setup-values');
  expect(machineService.inspectG3Import).toHaveBeenCalledExactlyOnceWith('C:\\settings');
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
  // Two sources: a G3, named as one and not Experimental.
  expect(nameValue()).toBe('Gweike G3');
  expect(screen.queryByText(/has been run on a Gweike G3 only/)).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  expect(machineService.applyG3Import).toHaveBeenCalledExactlyOnceWith(
    draft, 'Gweike G3', false);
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
    import_supported: true, board_read_supported: false,
    parameter_roots: [{ dir: '/Applications/Made Up.app', modified: null, sources: ['fiber', 'diode'] }],
  });
  const values = await screen.findByTestId('g3-setup-values');
  expect(values.textContent).toContain('Fiber1 to 4,000 kHz, power curve found');
  expect(values.textContent).not.toContain('Diode');
  expect(values.textContent).toContain('Door inputNot found');
  expect(values.textContent).toContain('Source switchNot found');
  // What was read decides it, and the owner is told what to expect.
  expect(screen.getByText(/has been run on a Gweike G3 only/)).toBeTruthy();
  expect(nameValue()).toBe('Galvo laser');
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  expect(machineService.applyG3Import).toHaveBeenCalledExactlyOnceWith(
    single, 'Galvo laser', true);
});

it('treats two laser sources without a door input or switch as another laser', async () => {
  // Made-up: two sources, but every G3 also has a door input and a source switch.
  for (const galvo of [
    { ...draft.galvo, cover_input_bit: undefined, cover_alarm_high: undefined, cover_check_disabled: true },
    { ...draft.galvo, g3_source_selector: undefined },
  ]) {
    const other: G3SetupDraft = { ...draft, galvo };
    vi.mocked(machineService.inspectG3Import).mockResolvedValue(other);
    vi.mocked(machineService.applyG3Import).mockResolvedValue(saved);
    onClose.mockClear();
    show({
      import_supported: true, board_read_supported: false,
      parameter_roots: [{ dir: 'C:\\settings', modified: null, sources: ['fiber', 'diode'] }],
    });
    await screen.findByTestId('g3-setup-values');
    expect(screen.getByText(/has been run on a Gweike G3 only/)).toBeTruthy();
    expect(nameValue()).toBe('Galvo laser');
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
    expect(machineService.applyG3Import).toHaveBeenLastCalledWith(other, 'Galvo laser', true);
    cleanup();
  }
});

it('reads the plugged-in laser, not saved settings, when it is not a G3', async () => {
  // Saved settings on this computer may be another laser's, such as a G3's.
  const one = { dir: 'C:\\settings', modified: null, sources: ['fiber', 'diode'] };
  const cases: [G3SetupCandidates, string | undefined][] = [
    [{ import_supported: true, board_read_supported: true, parameter_roots: [one] }, 'ACMER PM'],
    [{ import_supported: true, board_read_supported: true, parameter_roots: [one], other_board: true }, undefined],
  ];
  for (const [candidates, preset] of cases) {
    vi.mocked(machineService.readG3FromBoard).mockClear().mockResolvedValue(draft);
    vi.mocked(machineService.inspectG3Import).mockClear();
    show(candidates, preset);
    expect(await screen.findByTestId('g3-setup-values')).toBeTruthy();
    expect(machineService.readG3FromBoard).toHaveBeenCalledTimes(1);
    expect(machineService.inspectG3Import).not.toHaveBeenCalled();
    cleanup();
  }
});

it('says it is reading while it reads the one set of saved settings', async () => {
  vi.mocked(machineService.inspectG3Import).mockReturnValue(new Promise(() => {}));
  show({
    import_supported: true, board_read_supported: false,
    parameter_roots: [{ dir: 'C:\\settings', modified: null, sources: ['fiber', 'diode'] }],
  });
  expect(await screen.findByText("Reading your laser's settings...")).toBeTruthy();
  expect(screen.queryByText('Looking on this computer...')).toBeNull();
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
  expect((screen.getByRole('button', { name: 'Add laser (status only)' }) as HTMLButtonElement).disabled).toBe(true);
  fireEvent.click(screen.getByRole('button', { name: '/second' }));
  expect(await screen.findByTestId('g3-setup-values')).toBeTruthy();
  expect(machineService.inspectG3Import).toHaveBeenCalledExactlyOnceWith('/second');
});

it('still adds a laser whose settings could not be read', async () => {
  vi.mocked(machineService.inspectG3Import).mockRejectedValue(new Error('Unsupported laser mode 1.'));
  vi.mocked(machineService.addBasicG3).mockResolvedValue(saved);
  show({ ...nothing, import_supported: true, parameter_roots: [{ dir: '/only', modified: null, sources: [] }] });
  expect((await screen.findByRole('alert')).textContent).toBe('Unsupported laser mode 1.');
  expect(screen.getByText(/could not be read.*add the laser now with standard values/)).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: 'Add laser (status only)' }));
  await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  expect(machineService.addBasicG3).toHaveBeenCalledExactlyOnceWith('Galvo laser', false);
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
  expect((screen.getByRole('button', { name: 'Add laser (status only)' }) as HTMLButtonElement).disabled).toBe(false);
  fireEvent.click(screen.getByRole('button', { name: 'Choose folder...' }));
  expect(await screen.findByTestId('g3-setup-values')).toBeTruthy();
  expect(machineService.inspectG3Import).toHaveBeenCalledExactlyOnceWith('/chosen');
});

it('shows why saving failed and stays open', async () => {
  vi.mocked(machineService.addBasicG3).mockRejectedValue(new Error('Failed to persist the G3 machine profile'));
  show(nothing);
  fireEvent.click(await screen.findByRole('button', { name: 'Add laser (status only)' }));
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

it('reads the settings from the laser by itself when it opens', async () => {
  vi.mocked(machineService.readG3FromBoard).mockResolvedValue(draft);
  vi.mocked(machineService.applyG3Import).mockResolvedValue(saved);
  show({ ...nothing, board_read_supported: true });
  expect(await screen.findByText('A made-up warning from the reader.')).toBeTruthy();
  expect(machineService.readG3FromBoard).toHaveBeenCalledTimes(1);
  // Without lens maps this computer cannot run its jobs yet. Say so plainly.
  expect(screen.getByText(/Jobs on a laser set up this way/)).toBeTruthy();
  // Not the message for a computer that cannot read the laser.
  expect(screen.queryByText(/status only/)).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await waitFor(() => expect(machineService.applyG3Import).toHaveBeenCalledTimes(1));
});

it('promises no later jobs once the laser read gives a lens map for every source', async () => {
  const mapped = { ...draft, area: { red: { lens_map: {} }, blue: { lens_map: {} } } } as G3SetupDraft;
  vi.mocked(machineService.readG3FromBoard).mockResolvedValue(mapped);
  show({ ...nothing, board_read_supported: true });
  expect(await screen.findByTestId('g3-setup-values')).toBeTruthy();
  expect(screen.queryByText(/Jobs on a laser set up this way/)).toBeNull();
  expect(screen.queryByText(/library/i)).toBeNull();
});

it('offers no laser read where this computer cannot do one', async () => {
  show(nothing);
  expect(await screen.findByText(/connect to the G3 for status only/)).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Read from the laser' })).toBeNull();
});

it('says why the laser could not be read, and lets it be read again or added', async () => {
  vi.mocked(machineService.readG3FromBoard).mockRejectedValue('No galvo laser is connected over USB.');
  vi.mocked(machineService.addBasicG3).mockResolvedValue(saved);
  show({ ...nothing, board_read_supported: true });
  expect((await screen.findByRole('alert')).textContent).toContain('No galvo laser is connected over USB.');
  expect(machineService.readG3FromBoard).toHaveBeenCalledTimes(1);
  // Try again, or add it with standard values.
  fireEvent.click(screen.getByRole('button', { name: 'Read from the laser' }));
  await waitFor(() => expect(machineService.readG3FromBoard).toHaveBeenCalledTimes(2));
  fireEvent.click(await screen.findByRole('button', { name: 'Add laser (status only)' }));
  await waitFor(() => expect(machineService.addBasicG3).toHaveBeenCalledTimes(1));
});

it('waits for a choice instead of reading the laser when there are several saved settings', async () => {
  show({
    import_supported: true, board_read_supported: true,
    parameter_roots: [{ dir: '/first', modified: null, sources: [] }, { dir: '/second', modified: null, sources: [] }],
  });
  expect(await screen.findByText(/More than one set of laser settings/)).toBeTruthy();
  expect(machineService.readG3FromBoard).not.toHaveBeenCalled();
});

it('does not send a laser owner without its software to that software', async () => {
  vi.mocked(machineService.readG3FromBoard).mockRejectedValue('No galvo laser is connected over USB.');
  show({ ...nothing, import_supported: true, board_read_supported: true });
  expect(await screen.findByRole('button', { name: 'Read from the laser' })).toBeTruthy();
  expect(screen.queryByText(/Open the software that came with your laser/)).toBeNull();
});
