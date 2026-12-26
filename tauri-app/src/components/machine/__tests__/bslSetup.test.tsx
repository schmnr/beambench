import { DEFAULT_GALVO_TIMING } from '../../properties/GalvoTimingFields';
import { BslParameters } from '../BslParameters';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { BslImportedValues, BslSetup } from '../BslSetup';
import i18n from '../../../i18n';
import { machineService } from '../../../services/machineService';
import { useMachineStore } from '../../../stores/machineStore';
import type { BslSetupCandidates, BslSetupDraft, MachineProfile } from '../../../types/machine';

vi.mock('../../../services/machineService', () => ({
  machineService: {
    setBslTiming: vi.fn(), discoverBslSetup: vi.fn(), inspectBslImport: vi.fn(),
    applyBslImport: vi.fn(), addBasicBsl: vi.fn(), pickFolder: vi.fn(), backupBslBoard: vi.fn(), readBslFromBoard: vi.fn(),
    getMachineProfilePresets: vi.fn(async () => []),
  },
}));
const { openReview, galvoSetup } = vi.hoisted(() => ({ openReview: vi.fn(), galvoSetup: vi.fn() }));
vi.mock('../../dialogs/LaserOnboardingDialog', () => ({ useOnboardingHost: () => ({ openReview }) }));
vi.mock('../../../services/onboardingService', () => ({
  onboardingService: {
    galvoSetup,
    catalogPresets: vi.fn(async () => []),
    refreshLaserCatalog: vi.fn(async () => ({ status: 'unchanged' })),
  },
}));
const adoptBslMachine = vi.fn().mockResolvedValue(undefined);
const onClose = vi.fn();
afterEach(() => { cleanup(); vi.clearAllMocks(); });

const saved = { id: 'new-profile', name: 'Gweike G3' } as MachineProfile;
const nothing: BslSetupCandidates = {
  import_supported: false, board_read_supported: false, parameter_roots: [],
};
// Made-up values. No real machine's settings appear in tests.
const draft: BslSetupDraft = {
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

function show(candidates: BslSetupCandidates, presetName?: string) {
  vi.mocked(machineService.discoverBslSetup).mockResolvedValue(candidates);
  useMachineStore.setState({ adoptBslMachine });
  render(<BslSetup onClose={onClose} presetName={presetName} />);
}

const nameValue = () => (screen.getByLabelText('Name') as HTMLInputElement).value;

it('reads the selected USB board even with one local settings folder and keeps the folder picker', async () => {
  vi.mocked(machineService.discoverBslSetup).mockResolvedValue({
    import_supported:true, board_read_supported:true, parameter_roots:[{dir:'saved', sources:[]}],
  });
  vi.mocked(machineService.readBslFromBoard).mockResolvedValue(draft);
  render(<BslSetup onClose={onClose} usbPath="test / 3.2" />);
  await screen.findByTestId('bsl-setup-values');
  expect(machineService.readBslFromBoard).toHaveBeenCalledExactlyOnceWith('test / 3.2', expect.any(String));
  expect(machineService.inspectBslImport).not.toHaveBeenCalled();
  expect(screen.getByRole('button', {name:'Choose folder...'})).toBeTruthy();
});

it('adds a named status-only laser where this computer cannot import or run jobs', async () => {
  vi.mocked(machineService.addBasicBsl).mockResolvedValue(saved);
  show(nothing);
  expect(screen.getByRole('heading', { name: 'Set up galvo laser' })).toBeTruthy();
  expect(screen.getByRole('status').textContent).toBe('Looking on this computer...');
  expect(await screen.findByText(/connect to the laser for status only/)).toBeTruthy();
  fireEvent.change(screen.getByLabelText('Name'), { target: { value: 'Bench laser' } });
  fireEvent.click(screen.getByRole('button', { name: 'Add laser (status only)' }));
  await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  expect(machineService.addBasicBsl).toHaveBeenCalledExactlyOnceWith('Bench laser', false);
  expect(adoptBslMachine).toHaveBeenCalledExactlyOnceWith(saved);
  expect(machineService.applyBslImport).not.toHaveBeenCalled();
});

it('asks no question about which laser this is', async () => {
  show(nothing);
  expect(await screen.findByLabelText('Name')).toBeTruthy();
  expect(screen.queryByRole('checkbox')).toBeNull();
  expect(screen.queryByText(/only been tested on a real Gweike G3/)).toBeNull();
  expect(nameValue()).toBe('Galvo laser');
});

it('names a laser it cannot identify in the app language', async () => {
  await i18n.changeLanguage('de');
  try {
    show(nothing);
    expect((await screen.findByLabelText('Name') as HTMLInputElement).value).toBe('Galvo-Laser');
  } finally {
    cleanup();
    await i18n.changeLanguage('en');
  }
});

it('saves a laser chosen from the presets as another laser, under that name', async () => {
  vi.mocked(machineService.addBasicBsl).mockResolvedValue(saved);
  show(nothing, 'ACMER PM');
  expect(await screen.findByText(/only been tested on a real Gweike G3.*use Send laser details to tell us/)).toBeTruthy();
  expect(nameValue()).toBe('ACMER PM');
  fireEvent.click(screen.getByRole('button', { name: 'Add laser (status only)' }));
  await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  expect(machineService.addBasicBsl).toHaveBeenCalledExactlyOnceWith('ACMER PM', true);
});

it('keeps the preset name and saves another laser even when the settings have two sources', async () => {
  vi.mocked(machineService.readBslFromBoard).mockResolvedValue(draft);
  vi.mocked(machineService.applyBslImport).mockResolvedValue(saved);
  show({ ...nothing, board_read_supported: true }, 'ACMER PM');
  expect(await screen.findByTestId('bsl-setup-values')).toBeTruthy();
  expect(nameValue()).toBe('ACMER PM');
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  expect(machineService.applyBslImport).toHaveBeenCalledExactlyOnceWith(draft, 'ACMER PM', true);
});

it('saves a laser whose board is not a Gweike G3 board as another laser, even with two sources', async () => {
  vi.mocked(machineService.readBslFromBoard).mockResolvedValue(draft);
  vi.mocked(machineService.applyBslImport).mockResolvedValue(saved);
  show({ ...nothing, board_read_supported: true, other_board: true });
  expect(await screen.findByTestId('bsl-setup-values')).toBeTruthy();
  expect(screen.getByText(/only been tested on a real Gweike G3/)).toBeTruthy();
  expect(nameValue()).toBe('Galvo laser');
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  expect(machineService.applyBslImport).toHaveBeenCalledExactlyOnceWith(draft, 'Galvo laser', true);
});

it('adds a laser whose board is not a Gweike G3 board as another laser when it cannot be read', async () => {
  vi.mocked(machineService.readBslFromBoard).mockRejectedValue('Reading the laser failed.');
  vi.mocked(machineService.addBasicBsl).mockResolvedValue(saved);
  show({ ...nothing, board_read_supported: true, other_board: true });
  fireEvent.click(await screen.findByRole('button', { name: 'Add laser (status only)' }));
  await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  expect(machineService.addBasicBsl).toHaveBeenCalledExactlyOnceWith('Galvo laser', true);
});

it('keeps a name the owner typed while the laser was being read', async () => {
  let finish: (value: BslSetupDraft) => void = () => {};
  vi.mocked(machineService.readBslFromBoard).mockReturnValue(new Promise((resolve) => { finish = resolve; }));
  show({ ...nothing, board_read_supported: true });
  fireEvent.change(await screen.findByLabelText('Name'), { target: { value: 'Shop laser' } });
  finish(draft);
  expect(await screen.findByTestId('bsl-setup-values')).toBeTruthy();
  expect(nameValue()).toBe('Shop laser');
});

it('shows what it read from the laser and saves it as a machine', async () => {
  vi.mocked(machineService.inspectBslImport).mockResolvedValue(draft);
  vi.mocked(machineService.applyBslImport).mockResolvedValue(saved);
  show({
    import_supported: true, board_read_supported: false,
    parameter_roots: [{ dir: 'C:\\settings', modified: null, sources: ['fiber', 'diode'] }],
  });
  const values = await screen.findByTestId('bsl-setup-values');
  expect(machineService.inspectBslImport).toHaveBeenCalledExactlyOnceWith('C:\\settings', expect.any(String));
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
  // Two sources: a Gweike G3, named as one and not Experimental.
  expect(nameValue()).toBe('Gweike G3');
  expect(screen.queryByText(/only been tested on a real Gweike G3/)).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  expect(machineService.applyBslImport).toHaveBeenCalledExactlyOnceWith(
    draft, 'Gweike G3', false);
  expect(machineService.addBasicBsl).not.toHaveBeenCalled();
});

it('treats settings with one laser source as another laser and saves them as one', async () => {
  // Made-up: a fiber-only laser. Every Gweike G3 has two sources.
  const single: BslSetupDraft = {
    ...draft,
    galvo: {
      ...draft.galvo, cover_input_bit: undefined, g3_source_selector: undefined, cover_check_disabled: true,
      sources: [draft.galvo.sources[0]],
    },
    area: { red: {} },
    unresolved: [],
    findings: ['lcsparam.cfg: 1 source record(s), laser type 3'],
  };
  vi.mocked(machineService.inspectBslImport).mockResolvedValue(single);
  vi.mocked(machineService.applyBslImport).mockResolvedValue(saved);
  show({
    import_supported: true, board_read_supported: false,
    parameter_roots: [{ dir: '/Applications/Made Up.app', modified: null, sources: ['fiber', 'diode'] }],
  });
  const values = await screen.findByTestId('bsl-setup-values');
  expect(values.textContent).toContain('Fiber1 to 4,000 kHz, power curve found');
  expect(values.textContent).not.toContain('Diode');
  expect(values.textContent).toContain('Door inputNot found');
  expect(values.textContent).toContain('Source switchNot found');
  // What was read decides it, and the owner is told what to expect.
  expect(screen.getByText(/only been tested on a real Gweike G3/)).toBeTruthy();
  expect(nameValue()).toBe('Galvo laser');
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  expect(machineService.applyBslImport).toHaveBeenCalledExactlyOnceWith(
    single, 'Galvo laser', true);
});

it('treats two laser sources without a door input or switch as another laser', async () => {
  // Made-up: two sources, but every Gweike G3 also has a door input and a source switch.
  for (const galvo of [
    { ...draft.galvo, cover_input_bit: undefined, cover_alarm_high: undefined, cover_check_disabled: true },
    { ...draft.galvo, g3_source_selector: undefined },
  ]) {
    const other: BslSetupDraft = { ...draft, galvo };
    vi.mocked(machineService.inspectBslImport).mockResolvedValue(other);
    vi.mocked(machineService.applyBslImport).mockResolvedValue(saved);
    onClose.mockClear();
    show({
      import_supported: true, board_read_supported: false,
      parameter_roots: [{ dir: 'C:\\settings', modified: null, sources: ['fiber', 'diode'] }],
    });
    await screen.findByTestId('bsl-setup-values');
    expect(screen.getByText(/only been tested on a real Gweike G3/)).toBeTruthy();
    expect(nameValue()).toBe('Galvo laser');
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
    expect(machineService.applyBslImport).toHaveBeenLastCalledWith(other, 'Galvo laser', true);
    cleanup();
  }
});

it('calls a laser with an unknown laser type another laser', async () => {
  // Made-up: a door input, a switch and two sources, but a fiber type that
  // is neither the MOPA fiber (3) nor the PWM diode (0).
  const [fiber, ...rest] = draft.galvo.sources;
  const other: BslSetupDraft = {
    ...draft,
    galvo: { ...draft.galvo, sources: [{ ...fiber, g3_laser_mode: 5 }, ...rest] },
  };
  vi.mocked(machineService.inspectBslImport).mockResolvedValue(other);
  vi.mocked(machineService.applyBslImport).mockResolvedValue(saved);
  show({
    import_supported: true, board_read_supported: false,
    parameter_roots: [{ dir: 'C:\\settings', modified: null, sources: ['fiber', 'diode'] }],
  });
  await screen.findByTestId('bsl-setup-values');
  expect(screen.getByText(/only been tested on a real Gweike G3/)).toBeTruthy();
  expect(nameValue()).toBe('Galvo laser');
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  expect(machineService.applyBslImport).toHaveBeenLastCalledWith(other, 'Galvo laser', true);
});

it('reads the plugged-in laser, not saved settings, when it is not a Gweike G3', async () => {
  // Saved settings on this computer may be another laser's, such as a Gweike G3's.
  const one = { dir: 'C:\\settings', modified: null, sources: ['fiber', 'diode'] };
  const cases: [BslSetupCandidates, string | undefined][] = [
    [{ import_supported: true, board_read_supported: true, parameter_roots: [one] }, 'ACMER PM'],
    [{ import_supported: true, board_read_supported: true, parameter_roots: [one], other_board: true }, undefined],
  ];
  for (const [candidates, preset] of cases) {
    vi.mocked(machineService.readBslFromBoard).mockClear().mockResolvedValue(draft);
    vi.mocked(machineService.inspectBslImport).mockClear();
    show(candidates, preset);
    expect(await screen.findByTestId('bsl-setup-values')).toBeTruthy();
    expect(machineService.readBslFromBoard).toHaveBeenCalledTimes(1);
    expect(machineService.inspectBslImport).not.toHaveBeenCalled();
    cleanup();
  }
});

it('says it is reading while it reads the one set of saved settings', async () => {
  vi.mocked(machineService.inspectBslImport).mockReturnValue(new Promise(() => {}));
  show({
    import_supported: true, board_read_supported: false,
    parameter_roots: [{ dir: 'C:\\settings', modified: null, sources: ['fiber', 'diode'] }],
  });
  expect(await screen.findByText("Reading your laser's settings...")).toBeTruthy();
  expect(screen.queryByText('Looking on this computer...')).toBeNull();
});

it('asks which settings to read when it finds more than one set', async () => {
  vi.mocked(machineService.inspectBslImport).mockResolvedValue(draft);
  show({
    ...nothing, import_supported: true,
    parameter_roots: [
      { dir: '/first', modified: null, sources: [] }, { dir: '/second', modified: null, sources: [] },
    ],
  });
  expect(await screen.findByText(/More than one set of laser settings/)).toBeTruthy();
  expect(machineService.inspectBslImport).not.toHaveBeenCalled();
  // Nothing can be saved until one is chosen.
  expect((screen.getByRole('button', { name: 'Add laser (status only)' }) as HTMLButtonElement).disabled).toBe(true);
  fireEvent.click(screen.getByRole('button', { name: '/second' }));
  expect(await screen.findByTestId('bsl-setup-values')).toBeTruthy();
  expect(machineService.inspectBslImport).toHaveBeenCalledExactlyOnceWith('/second', expect.any(String));
});

it('still adds a laser whose settings could not be read', async () => {
  vi.mocked(machineService.inspectBslImport).mockRejectedValue(new Error('Unsupported laser mode 1.'));
  vi.mocked(machineService.addBasicBsl).mockResolvedValue(saved);
  show({ ...nothing, import_supported: true, parameter_roots: [{ dir: '/only', modified: null, sources: [] }] });
  expect((await screen.findByRole('alert')).textContent).toBe('Unsupported laser mode 1.');
  expect(screen.getByText(/could not be read.*add the laser now with standard values/)).toBeTruthy();
  fireEvent.click(screen.getByRole('button', { name: 'Add laser (status only)' }));
  await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  expect(machineService.addBasicBsl).toHaveBeenCalledExactlyOnceWith('Galvo laser', false);
  expect(machineService.applyBslImport).not.toHaveBeenCalled();
});

it('offers the settings again when reading them failed', async () => {
  vi.mocked(machineService.inspectBslImport).mockRejectedValueOnce(new Error('Reading the settings failed'));
  show({ ...nothing, import_supported: true, parameter_roots: [{ dir: '/only', modified: null, sources: [] }] });
  expect((await screen.findByRole('alert')).textContent).toBe('Reading the settings failed');
  expect(screen.queryByText(/More than one set/)).toBeNull();
  vi.mocked(machineService.inspectBslImport).mockResolvedValue(draft);
  fireEvent.click(screen.getByRole('button', { name: '/only' }));
  expect(await screen.findByTestId('bsl-setup-values')).toBeTruthy();
  expect(screen.queryByRole('alert')).toBeNull();
});

it('lets a folder be chosen when no settings are found, and can still add a galvo laser', async () => {
  vi.mocked(machineService.pickFolder).mockResolvedValue('/chosen');
  vi.mocked(machineService.inspectBslImport).mockResolvedValue(draft);
  show({ ...nothing, import_supported: true });
  expect(await screen.findByText(/could not find your laser's settings/)).toBeTruthy();
  expect((screen.getByRole('button', { name: 'Add laser (status only)' }) as HTMLButtonElement).disabled).toBe(false);
  fireEvent.click(screen.getByRole('button', { name: 'Choose folder...' }));
  expect(await screen.findByTestId('bsl-setup-values')).toBeTruthy();
  expect(machineService.inspectBslImport).toHaveBeenCalledExactlyOnceWith('/chosen', expect.any(String));
});

it('shows why saving failed and stays open', async () => {
  vi.mocked(machineService.addBasicBsl).mockRejectedValue(new Error('Failed to persist the galvo machine profile'));
  show(nothing);
  fireEvent.click(await screen.findByRole('button', { name: 'Add laser (status only)' }));
  expect((await screen.findByRole('alert')).textContent).toBe('Failed to persist the galvo machine profile');
  expect(onClose).not.toHaveBeenCalled();
  expect(adoptBslMachine).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
  expect(onClose).toHaveBeenCalledTimes(1);
});

it('lists where imported values came from', () => {
  render(<BslImportedValues record={{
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
  vi.mocked(machineService.readBslFromBoard).mockResolvedValue(draft);
  vi.mocked(machineService.applyBslImport).mockResolvedValue(saved);
  show({ ...nothing, board_read_supported: true });
  expect(await screen.findByText('A made-up warning from the reader.')).toBeTruthy();
  expect(machineService.readBslFromBoard).toHaveBeenCalledTimes(1);
  // Without lens maps this computer cannot run its jobs yet. Say so plainly.
  expect(screen.getByText(/Jobs on a laser set up this way/)).toBeTruthy();
  // Not the message for a computer that cannot read the laser.
  expect(screen.queryByText(/status only/)).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await waitFor(() => expect(machineService.applyBslImport).toHaveBeenCalledTimes(1));
});

it('promises no later jobs once the laser read gives a lens map for every source', async () => {
  const mapped = { ...draft, area: { red: { lens_map: {} }, blue: { lens_map: {} } } } as BslSetupDraft;
  vi.mocked(machineService.readBslFromBoard).mockResolvedValue(mapped);
  show({ ...nothing, board_read_supported: true });
  expect(await screen.findByTestId('bsl-setup-values')).toBeTruthy();
  expect(screen.queryByText(/Jobs on a laser set up this way/)).toBeNull();
  expect(screen.queryByText(/library/i)).toBeNull();
});

it('shows a power curve notice', async () => {
  vi.mocked(machineService.readBslFromBoard).mockResolvedValue({
    ...draft,
    notices: [
      { kind: 'power_curve_not_plain', source: 'Fiber' },
      { kind: 'power_curve_missing', source: 'Second fiber' },
    ],
  });
  show({ ...nothing, board_read_supported: true });
  expect(await screen.findByText(/^Fiber: jobs will not start yet, because Beam Bench cannot follow this power curve/)).toBeTruthy();
  expect(screen.getByText(/^Second fiber: jobs will not start yet/)).toBeTruthy();
});

it('hides jobs later when a laser update turned jobs off', async () => {
  vi.mocked(machineService.readBslFromBoard).mockResolvedValue({
    ...draft,
    notices: [{ kind: 'catalog_refused', note: { en: 'this board marks at the wrong power.', xx: 'not this one.' } }],
  });
  show({ ...nothing, board_read_supported: true });
  expect(await screen.findByText('Jobs are off for this laser for now: this board marks at the wrong power.')).toBeTruthy();
  expect(screen.queryByText(/Jobs on a laser set up this way/)).toBeNull();
});

it('offers no laser read where this computer cannot do one', async () => {
  show(nothing);
  expect(await screen.findByText(/connect to the laser for status only/)).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Read from the laser' })).toBeNull();
});

it('says why the laser could not be read, and lets it be read again or added', async () => {
  vi.mocked(machineService.readBslFromBoard).mockRejectedValue('No galvo laser is connected over USB.');
  vi.mocked(machineService.addBasicBsl).mockResolvedValue(saved);
  show({ ...nothing, board_read_supported: true });
  expect((await screen.findByRole('alert')).textContent).toContain('No galvo laser is connected over USB.');
  expect(machineService.readBslFromBoard).toHaveBeenCalledTimes(1);
  // Try again, or add it with standard values.
  fireEvent.click(screen.getByRole('button', { name: 'Read from the laser' }));
  await waitFor(() => expect(machineService.readBslFromBoard).toHaveBeenCalledTimes(2));
  fireEvent.click(await screen.findByRole('button', { name: 'Add laser (status only)' }));
  await waitFor(() => expect(machineService.addBasicBsl).toHaveBeenCalledTimes(1));
});

it('waits for a choice instead of reading the laser when there are several saved settings', async () => {
  show({
    import_supported: true, board_read_supported: true,
    parameter_roots: [{ dir: '/first', modified: null, sources: [] }, { dir: '/second', modified: null, sources: [] }],
  });
  expect(await screen.findByText(/More than one set of laser settings/)).toBeTruthy();
  expect(machineService.readBslFromBoard).not.toHaveBeenCalled();
});

it('does not send a laser owner without its software to that software', async () => {
  vi.mocked(machineService.readBslFromBoard).mockRejectedValue('No galvo laser is connected over USB.');
  show({ ...nothing, import_supported: true, board_read_supported: true });
  expect(await screen.findByRole('button', { name: 'Read from the laser' })).toBeTruthy();
  expect(screen.queryByText(/Open the software that came with your laser/)).toBeNull();
});

it.each([true, false])('offers Send laser details after a read, worked or failed (worked %s)', async (worked) => {
  const fingerprint = {
    key: 'usb:04b4:1004', transport: 'raw_usb' as const, vendor_id: 0x04b4, product_id: 0x1004,
    generic_bridge: false, reply_signature: 'bsl1;board=-;',
  };
  // Nothing has been read until the laser answers.
  galvoSetup.mockResolvedValue(null);
  let finish = () => {};
  vi.mocked(machineService.readBslFromBoard).mockReturnValue(new Promise((resolve, reject) => {
    finish = () => {
      galvoSetup.mockResolvedValue({ fingerprint, shape: null, findings: [], outcome: worked ? 'read' : 'failed: x' });
      if (worked) resolve(draft); else reject('Reading the laser failed.');
    };
  }));
  show({ ...nothing, board_read_supported: true }, 'ACMER PM');
  await screen.findByLabelText('Name');
  expect(screen.queryByRole('button', { name: 'Send laser details' })).toBeNull();
  finish();
  fireEvent.click(await screen.findByRole('button', { name: 'Send laser details' }));
  expect(openReview).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({
    brand_and_model: 'ACMER PM', motion_kind: 'galvo', laser_sources: worked ? 'Fiber, Diode' : '',
  }), fingerprint);
});

it('can replace a local draft with settings from the board without applying either', async () => {
  vi.mocked(machineService.inspectBslImport).mockResolvedValue(draft);
  vi.mocked(machineService.readBslFromBoard).mockResolvedValue({ ...draft, warnings: ['New board draft'] });
  show({ import_supported: true, board_read_supported: true, parameter_roots: [{ dir: 'saved', sources: [] }] });
  await screen.findByTestId('bsl-setup-values');
  expect(machineService.readBslFromBoard).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole('button', { name: 'Read from the laser' }));
  await screen.findByText('New board draft');
  expect(machineService.applyBslImport).not.toHaveBeenCalled();
});

it('backs up to a new folder without applying a profile or losing the draft', async () => {
  vi.mocked(machineService.readBslFromBoard).mockResolvedValue({
    ...draft, area: { red: { profile: { offset_x_mm: 0, offset_y_mm: 0.1, galvo_size_mm: 185, work_area_mm: 170,
      rotation_deg: 0, reverse_x: false, reverse_y: true, swap_xy: false, grid_sha256: 'abcd1234' } } },
  });
  vi.mocked(machineService.backupBslBoard).mockResolvedValue('folder/backup-example');
  show({ ...nothing, board_read_supported: true });
  await screen.findByTestId('bsl-setup-values');
  expect(screen.getByTestId('bsl-parameters').textContent).toContain('0 / 0.1 mm');
  fireEvent.click(screen.getByRole('button', { name: /Back up settings from the laser/ }));
  await screen.findByText(/folder\/backup-example/);
  expect(machineService.backupBslBoard).toHaveBeenCalledExactlyOnceWith(undefined);
  expect(screen.getByTestId('bsl-setup-values')).toBeTruthy();
  expect(machineService.applyBslImport).not.toHaveBeenCalled();
});

it('keeps the imported geometry and submits an independent source correction', async () => {
  const profile = { work_area_mm: 110, galvo_size_mm: 150, rotation_deg: 0, offset_x_mm: 0.4, offset_y_mm: -0.1,
    reverse_x: false, reverse_y: false, swap_xy: false, grid_sha256: 'abc' };
  const red = { profile, scanner_input: {}, lens_map: {} };
  vi.mocked(machineService.inspectBslImport).mockResolvedValue({ ...draft, pen_timing: DEFAULT_GALVO_TIMING, area: { red, blue: {} } });
  vi.mocked(machineService.applyBslImport).mockResolvedValue(saved);
  show({ ...nothing, import_supported: true, parameter_roots: [{ dir: 'settings', sources: [] }] });
  const option = await screen.findByLabelText('Use timing shared by all saved pens');
  expect((option as HTMLInputElement).checked).toBe(false);
  fireEvent.click(option);
  const input = await screen.findByLabelText('Offset X (mm)');
  fireEvent.change(input, { target: { value: '0.53' } });
  fireEvent.blur(input);
  fireEvent.click(screen.getByRole('button', { name: 'Save' }));
  await waitFor(() => expect(machineService.applyBslImport).toHaveBeenCalled());
  expect(vi.mocked(machineService.applyBslImport).mock.calls[0][0].use_pen_timing).toBe(true);
  expect(vi.mocked(machineService.applyBslImport).mock.calls[0][0].area).toEqual({
    red: { ...red, alignment: { offset_x_mm: 0.53, offset_y_mm: -0.1, rotation_deg: 0 } }, blue: {},
  });
});

it('saves scanner timing for just the selected profile', async () => {
  const reload = vi.fn();
  const old = useMachineStore.getState();
  useMachineStore.setState({ sessionState: 'disconnected', loadProfiles: reload });
  try {
    render(<BslParameters galvo={{ ...draft.galvo, timing: { polygon_delay_us: 51 } }} profileId="abc" />);
    fireEvent.click(screen.getByText('Advanced laser parameters'));
    fireEvent.click(screen.getByRole('button', { name: 'Timing' }));
    const input = screen.getByLabelText('Jump delay (µs)');
    fireEvent.change(input, { target: { value: '45' } });
    fireEvent.blur(input);
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(reload).toHaveBeenCalled());
    expect(machineService.setBslTiming).toHaveBeenCalledWith('abc', expect.objectContaining({
      jump_delay_short_us: 45, polygon_delay_us: 51,
    }));
  } finally {
    cleanup();
    useMachineStore.setState(old);
  }
});

it('only applies the nine-point fit after review', () => {
  const profile = { work_area_mm: 110, galvo_size_mm: 150, rotation_deg: 0, offset_x_mm: 0, offset_y_mm: 0,
    reverse_x: false, reverse_y: false, swap_xy: false, grid_sha256: 'abc' };
  const red = { profile, scanner_input: { rotateCenter: { x: 0, y: 0 } }, lens_map: {} };
  const apply = vi.fn();
  render(<BslParameters galvo={draft.galvo} area={{ red }} onAlign={apply} />);
  for (const title of ['Advanced laser parameters', 'Local alignment', 'Nine-point alignment']) {
    fireEvent.click(screen.getByText(title));
  }
  const box = screen.getByLabelText(/Paste nine rows/);
  const value = [-20,0,20].flatMap(x => [-20,0,20].map(y => [x,y,x+0.5,y].join(' '))).join('\n');
  fireEvent.change(box, { target: { value } });
  expect(apply).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole('button', { name: 'Apply' }));
  expect(apply).toHaveBeenCalledWith('red', { offset_x_mm: -0.5, offset_y_mm: 0, rotation_deg: 0 });
});

it('warns and disables Save when manual X and Y alignment exceeds 2 mm total translation', async () => {
  const profile = { work_area_mm: 110, galvo_size_mm: 150, rotation_deg: 0, offset_x_mm: 0, offset_y_mm: 0,
    reverse_x: false, reverse_y: false, swap_xy: false, grid_sha256: 'abc' };
  const red = { profile, scanner_input: {}, lens_map: {} };
  vi.mocked(machineService.inspectBslImport).mockResolvedValue({ ...draft, area: { red, blue: {} } });
  show({ ...nothing, import_supported: true, parameter_roots: [{ dir: 'settings', sources: [] }] });
  const xInput = await screen.findByLabelText('Offset X (mm)');
  const yInput = screen.getByLabelText('Offset Y (mm)');
  fireEvent.change(xInput, { target: { value: '1.5' } });
  fireEvent.blur(xInput);
  fireEvent.change(yInput, { target: { value: '1.5' } });
  fireEvent.blur(yInput);
  expect(screen.getByRole('alert').textContent).toMatch(/2 mm/);
  expect((screen.getByRole('button', { name: 'Save' }) as HTMLButtonElement).disabled).toBe(true);
});

it('shows Windows capture escalation when a BSL board read fails on Windows', async () => {
  const onOnboard = vi.fn();
  const originalPlatform = navigator.platform;
  const originalUserAgent = navigator.userAgent;
  Object.defineProperty(navigator, 'platform', { value: 'Win32', configurable: true });
  Object.defineProperty(navigator, 'userAgent', { value: 'Windows NT 10.0', configurable: true });
  try {
    vi.mocked(machineService.discoverBslSetup).mockResolvedValue({ ...nothing, board_read_supported: true });
    vi.mocked(machineService.readBslFromBoard).mockRejectedValue(
      new Error('[bsl_setup_receive_timeout] timed out'),
    );
    galvoSetup.mockResolvedValue({ fingerprint: null, shape: null, findings: ['step: reading'], outcome: 'failed: timeout' });
    render(<BslSetup onClose={onClose} onOnboard={onOnboard} presetName="ACMER PM" />);
    const notice = await screen.findByTestId('bsl-setup-escalation');
    expect(notice.textContent).toMatch(/record your manufacturer's software on Windows/i);
    fireEvent.click(screen.getByTestId('bsl-setup-open-capture'));
    expect(onOnboard).toHaveBeenCalledTimes(1);
    expect(await screen.findByRole('button', { name: 'Send laser details' })).toBeTruthy();
  } finally {
    Object.defineProperty(navigator, 'platform', { value: originalPlatform, configurable: true });
    Object.defineProperty(navigator, 'userAgent', { value: originalUserAgent, configurable: true });
  }
});

it('states upfront that Windows is required for recording when a BSL board read fails on macOS', async () => {
  const onOnboard = vi.fn();
  const originalPlatform = navigator.platform;
  const originalUserAgent = navigator.userAgent;
  Object.defineProperty(navigator, 'platform', { value: 'MacIntel', configurable: true });
  Object.defineProperty(navigator, 'userAgent', { value: 'Mozilla/5.0 (Mac OS X 14_0)', configurable: true });
  try {
    vi.mocked(machineService.discoverBslSetup).mockResolvedValue({ ...nothing, board_read_supported: true });
    vi.mocked(machineService.readBslFromBoard).mockRejectedValue(
      new Error('[bsl_unexpected_reply] wrong_length'),
    );
    galvoSetup.mockResolvedValue({ fingerprint: null, shape: null, findings: ['step: reading'], outcome: 'failed: wrong_length' });
    render(<BslSetup onClose={onClose} onOnboard={onOnboard} presetName="ACMER PM" />);
    const notice = await screen.findByTestId('bsl-setup-escalation');
    expect(notice.textContent).toMatch(/requires a Windows PC once/i);
    expect(screen.queryByTestId('bsl-setup-open-capture')).toBeNull();
    expect(await screen.findByRole('button', { name: 'Send laser details' })).toBeTruthy();
  } finally {
    Object.defineProperty(navigator, 'platform', { value: originalPlatform, configurable: true });
    Object.defineProperty(navigator, 'userAgent', { value: originalUserAgent, configurable: true });
  }
});

it('ignores a delayed galvoSetup lookup from an earlier setup attempt', async () => {
  vi.mocked(machineService.discoverBslSetup).mockResolvedValue({ ...nothing, board_read_supported: true });
  vi.mocked(machineService.readBslFromBoard)
    .mockRejectedValueOnce(new Error('[bsl_status_timeout] first timeout'))
    .mockRejectedValueOnce(new Error('[bsl_unexpected_reply] second reply'));

  let resolveFirst!: (value: unknown) => void;
  galvoSetup
    .mockImplementationOnce(() => new Promise((resolve) => { resolveFirst = resolve; }))
    .mockResolvedValueOnce({
      record_id: 'rec-second',
      fingerprint: null,
      shape: null,
      findings: ['step: second'],
      outcome: 'failed: second reply',
    });

  render(<BslSetup onClose={onClose} presetName="ACMER PM" />);
  const retryBtn = await screen.findByRole('button', { name: 'Read from the laser' });
  fireEvent.click(retryBtn);

  const sendBtn = await screen.findByRole('button', { name: 'Send laser details' });

  // Now the delayed first lookup resolves — it must NOT overwrite rec-second.
  resolveFirst({
    record_id: 'rec-first-stale',
    fingerprint: null,
    shape: null,
    findings: ['step: first'],
    outcome: 'failed: first timeout',
  });
  await Promise.resolve();
  await Promise.resolve();

  fireEvent.click(sendBtn);
  expect(openReview).toHaveBeenCalledTimes(1);
  expect(openReview).toHaveBeenCalledWith(expect.anything(), null, 'rec-second');
});

it('shows moving-head preset matches when typing a gantry model after a missing galvo read and sends unknown motion', async () => {
  const onSetup = vi.fn();
  vi.mocked(machineService.discoverBslSetup).mockResolvedValue({ ...nothing, board_read_supported: true });
  vi.mocked(machineService.readBslFromBoard).mockRejectedValue('No galvo laser is connected over USB.');
  vi.mocked(machineService.getMachineProfilePresets).mockResolvedValue([
    { id: 'acmer_s2', name: 'ACMER S2 (4W / 7W / 12W / 20W)' } as never,
    { id: 'acmer_s2_pro_36w', name: 'ACMER S2 Pro 36W' } as never,
  ]);
  galvoSetup.mockResolvedValue({
    record_id: 'rec-no-galvo',
    fingerprint: null,
    shape: null,
    findings: ['step: reading from the laser'],
    outcome: 'failed: No galvo laser is connected over USB.',
  });

  render(<BslSetup onClose={onClose} onSetup={onSetup} />);
  const nameInput = await screen.findByLabelText('Name');
  fireEvent.change(nameInput, { target: { value: 'acmer s2' } });

  await screen.findByText(/These presets are for moving heads/);
  const sendBtn = await screen.findByRole('button', { name: 'Send laser details' });
  fireEvent.click(sendBtn);
  expect(openReview).toHaveBeenCalledExactlyOnceWith(
    expect.objectContaining({ brand_and_model: 'acmer s2', motion_kind: 'unknown' }),
    null,
    'rec-no-galvo',
    onSetup,
  );

  const basePreset = await screen.findByRole('button', { name: /ACMER S2 \(4W/ });
  fireEvent.click(basePreset);
  expect(onClose).toHaveBeenCalledTimes(1);
  expect(onSetup).toHaveBeenCalledExactlyOnceWith({
    kind: 'preset',
    id: 'acmer_s2',
    name: 'ACMER S2 (4W / 7W / 12W / 20W)',
    galvo: false,
  });
});
