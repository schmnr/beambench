import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { useMachineStore } from '../../../stores/machineStore';
import { MachinePresetPanel } from '../MachinePresetPanel';
import { MatchList } from '../PresetMatches';
import { usbFlatbedPresetCases } from '../../../test-utils/usbFlatbedPresets';
import i18n from '../../../i18n';
import { machineService } from '../../../services/machineService';
import { onboardingService } from '../../../services/onboardingService';
import type { MachineProfile, MachineProfilePreset } from '../../../types/machine';
import type { CatalogPreset } from '../../../types/onboarding';

vi.mock('../../../services/machineService', () => ({
  machineService: {
    pickDeviceFileImportPath: vi.fn(),
    previewDeviceFileImport: vi.fn(),
    previewE3Timing: vi.fn(),
    inspectE3Lens: vi.fn(),
    getMachineProfilePresets: vi.fn(),
    getMachineProfilePresetDiff: vi.fn(),
    applyMachineProfilePreset: vi.fn(),
  },
}));
vi.mock('../../../services/onboardingService', () => ({
  onboardingService: { catalogPresets: vi.fn(async () => []) },
}));
afterEach(() => { cleanup(); vi.clearAllMocks(); });

/** A machine preset published in the laser catalog. */
const published = (id: string, name: string, after: string | null, description: Record<string, string> = {
  en: `${name} from the catalog.`,
}): CatalogPreset => ({ id, name, setup: 'bsl', after, description });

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

it.each(['uv', 'co2'])('offers a BSL %s laser like any other, with its advice', async (source_kind) => {
  const model = {
    ...preset('example', 'Example A'),
    firmware_type: 'bsl',
    advisory_text: 'Check the frame before marking.',
    source_capabilities: { source_kind },
  };
  vi.mocked(machineService.getMachineProfilePresets).mockResolvedValue([model]);
  render(<MachinePresetPanel profile={profile} profileExists dirty={false} onApplied={vi.fn()} />);
  expect(await optionNames()).toEqual(['Example A']);
  expect(screen.queryByRole('note')).toBeNull();
  expect(screen.getByText(model.advisory_text)).toBeTruthy();
});

it('lists the ACMER PM after the other ACMER machines where setup can be opened', async () => {
  show(vi.fn());
  expect(await optionNames()).toEqual(['ACMER P2 10W', 'ACMER S2 Pro 36W', 'ACMER PM', 'Ortur LM1']);
});

it('does not list the ACMER PM where no setup can be opened', async () => {
  show();
  expect(await optionNames()).toEqual(['ACMER P2 10W', 'ACMER S2 Pro 36W', 'Ortur LM1']);
});

it.each(['preset', 'profile'])('rejects a late preview after switching the %s', async (change) => {
  vi.mocked(machineService.getMachineProfilePresets).mockResolvedValue([
    preset('acmer_p2', 'ACMER P2'), preset('acmer_s2', 'ACMER S2'),
  ]);
  let finishPreview!: () => void;
  vi.mocked(machineService.getMachineProfilePresetDiff).mockReturnValueOnce(new Promise(resolve => {
    finishPreview = () => resolve([{ field: 'bed_width_mm', old: '300', new: '420' }]);
  }));
  const props = { profile, profileExists: true, dirty: false, onApplied: vi.fn(), presetRequest: { id: 'acmer_p2' } };
  const { rerender } = render(<MachinePresetPanel {...props} />);
  await waitFor(() => expect(trigger().disabled).toBe(false));
  fireEvent.click(screen.getByTestId('machine-preset-preview'));
  expect(machineService.getMachineProfilePresetDiff).toHaveBeenCalledWith('p1', 'acmer_p2');

  const next = change === 'preset' ? { presetRequest: { id: 'acmer_s2' } } : { profile: { ...profile, id: 'p2' } };
  rerender(<MachinePresetPanel {...props} {...next} />);
  expect(trigger().disabled).toBe(false);
  await act(async () => finishPreview());
  expect(screen.queryByText('bed_width_mm')).toBeNull();
  const apply = screen.getByTestId('machine-preset-apply') as HTMLButtonElement;
  expect(apply.disabled).toBe(true);
  fireEvent.click(apply);
  expect(machineService.applyMachineProfilePreset).not.toHaveBeenCalled();
  vi.mocked(machineService.getMachineProfilePresetDiff).mockResolvedValueOnce([]);
  fireEvent.click(screen.getByTestId('machine-preset-preview'));
  await waitFor(() => expect(apply.disabled).toBe(false));
  expect(machineService.getMachineProfilePresetDiff).toHaveBeenLastCalledWith(
    change === 'profile' ? 'p2' : 'p1', change === 'preset' ? 'acmer_s2' : 'acmer_p2',
  );
});

it.each([
  ['success', 'profile'], ['failure', 'profile'], ['success', 'draft'], ['failure', 'preset'],
])('keeps a late apply %s out of the new %s', async (outcome, change) => {
  vi.mocked(machineService.getMachineProfilePresets).mockResolvedValue([
    preset('acmer_p2', 'ACMER P2'), preset('acmer_s2', 'ACMER S2'),
  ]);
  vi.mocked(machineService.getMachineProfilePresetDiff).mockResolvedValueOnce([]);
  let finish!: () => void;
  vi.mocked(machineService.applyMachineProfilePreset).mockReturnValueOnce(new Promise((resolve, reject) => {
    finish = () => outcome === 'success'
      ? resolve({ applied: true, profile, diff: [] })
      : reject('Old profile failed');
  }));
  const props = { profile, profileExists: true, dirty: false, onApplied: vi.fn() };
  const { rerender } = render(<MachinePresetPanel {...props} />);
  await waitFor(() => expect(trigger().disabled).toBe(false));
  fireEvent.click(screen.getByTestId('machine-preset-preview'));
  const apply = screen.getByTestId('machine-preset-apply') as HTMLButtonElement;
  await waitFor(() => expect(apply.disabled).toBe(false));
  fireEvent.click(apply);
  expect(machineService.applyMachineProfilePreset).toHaveBeenCalledWith('p1', 'acmer_p2', true);
  const next = change === 'draft' ? { dirty: true } : change === 'preset'
    ? { presetRequest: { id: 'acmer_s2' } }
    : { profile: { ...profile, id: 'p2' } };
  rerender(<MachinePresetPanel {...props} {...next} />);
  const reload = vi.spyOn(useMachineStore.getState(), 'loadProfiles').mockResolvedValue(undefined);
  try {
    await act(async () => finish());
    expect(props.onApplied).not.toHaveBeenCalled();
    expect(screen.queryByText('Old profile failed')).toBeNull();
    expect(reload).toHaveBeenCalledTimes(outcome === 'success' ? 1 : 0);
    if (change === 'draft') rerender(<MachinePresetPanel {...props} />);
    expect(apply.disabled).toBe(true);
  } finally {
    reload.mockRestore();
  }
});

it('reveals the incoming preset and its preview controls over an existing search', async () => {
  vi.mocked(machineService.getMachineProfilePresets).mockResolvedValue([
    preset('acmer_p2', 'ACMER P2'), preset('acmer_s2', 'ACMER S2'),
  ]);
  const props = { profile, profileExists: true, dirty: false, onApplied: vi.fn() };
  const { rerender } = render(<MachinePresetPanel {...props} />);
  const search = screen.getByLabelText('Search by brand or model') as HTMLInputElement;
  fireEvent.change(search, { target: { value: 'P2' } });
  await screen.findByRole('button', { name: /ACMER P2/ });
  rerender(<MachinePresetPanel {...props} presetRequest={{ id: 'acmer_s2' }} />);
  expect(search.value).toBe('');
  expect(trigger().textContent).toContain('ACMER S2');
  expect((screen.getByTestId('machine-preset-preview') as HTMLButtonElement).disabled).toBe(false);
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

it('lists a catalog preset after its neighbour and opens galvo setup with its name', async () => {
  vi.mocked(onboardingService.catalogPresets).mockResolvedValue([published('sample_galvo', 'Sample Galvo', 'acmer_p2')]);
  const onGalvoSetup = vi.fn();
  show(onGalvoSetup);
  await waitFor(() => expect(onboardingService.catalogPresets).toHaveBeenCalled());
  await waitFor(async () => expect(await optionNames()).toEqual([
    'ACMER P2 10W', 'Sample Galvo', 'ACMER S2 Pro 36W', 'ACMER PM', 'Ortur LM1',
  ]));
  await choose('Sample Galvo');
  expect(screen.getByText('Sample Galvo from the catalog.')).toBeTruthy();
  expect(screen.queryByTestId('machine-preset-apply')).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: 'Set up this laser' }));
  expect(onGalvoSetup).toHaveBeenCalledExactlyOnceWith('Sample Galvo');
});

it('puts a catalog preset with no neighbour at the end', async () => {
  vi.mocked(onboardingService.catalogPresets).mockResolvedValue([
    published('first_galvo', 'First Galvo', null), published('second_galvo', 'Second Galvo', 'nothing_'),
  ]);
  show(vi.fn());
  await waitFor(async () => expect(await optionNames()).toEqual([
    'ACMER P2 10W', 'ACMER S2 Pro 36W', 'ACMER PM', 'Ortur LM1', 'First Galvo', 'Second Galvo',
  ]));
});

it('ignores a catalog preset with a built-in id', async () => {
  vi.mocked(onboardingService.catalogPresets).mockResolvedValue([
    published('ortur_lm1', 'Not Ortur', null), published('acmer_pm', 'Not ACMER', null),
  ]);
  show(vi.fn());
  await waitFor(() => expect(onboardingService.catalogPresets).toHaveBeenCalled());
  await act(async () => {});
  expect(await optionNames()).toEqual(['ACMER P2 10W', 'ACMER S2 Pro 36W', 'ACMER PM', 'Ortur LM1']);
});

it('lists no catalog presets where no setup can be opened', async () => {
  vi.mocked(onboardingService.catalogPresets).mockResolvedValue([published('sample_galvo', 'Sample Galvo', null)]);
  show();
  await act(async () => {});
  expect(await optionNames()).toEqual(['ACMER P2 10W', 'ACMER S2 Pro 36W', 'Ortur LM1']);
});

it('uses the base language, then English, for the description', async () => {
  vi.mocked(onboardingService.catalogPresets).mockResolvedValue([
    published('local_galvo', 'Local Galvo', null, { en: 'English text.', pt: 'Texto em português.' }),
    published('plain_galvo', 'Plain Galvo', null, { en: 'Only English.', de: 'Nur Deutsch.' }),
  ]);
  await act(async () => { await i18n.changeLanguage('pt-BR'); });
  try {
    show(vi.fn());
    await waitFor(async () => expect(await optionNames()).toContain('Local Galvo'));
    await choose('Local Galvo');
    expect(screen.getByText('Texto em português.')).toBeTruthy();
    await choose('Plain Galvo');
    expect(screen.getByText('Only English.')).toBeTruthy();
  } finally {
    await act(async () => { await i18n.changeLanguage('en'); });
  }
});

it('searches the galvo catalog by model and waits for explicit setup', async () => {
  vi.mocked(onboardingService.catalogPresets).mockResolvedValue([published('test_galvo', 'Test Galvo M50', null)]);
  const open = vi.fn();
  show(open);
  const search = screen.getByLabelText('Search by brand or model');
  fireEvent.change(search, { target: { value: 'm50' } });
  fireEvent.click(await screen.findByRole('button', { name: /Test Galvo M50/ }));
  expect(open).not.toHaveBeenCalled();
  expect(screen.queryByTestId('machine-preset-apply')).toBeNull();
  fireEvent.click(screen.getByRole('button', { name: 'Set up this laser' }));
  expect(open).toHaveBeenCalledExactlyOnceWith('Test Galvo M50');
});

it('matches a CO₂ model without suggesting an unrelated variant or applying settings', async () => {
  vi.mocked(machineService.getMachineProfilePresets).mockResolvedValue([
    preset('hurricane', 'AtomStack Hurricane 55W CO2'), preset('s9', 'Sculpfun S9 (5.5W)'),
  ]);
  render(<MachinePresetPanel profile={profile} profileExists dirty={false} onApplied={vi.fn()} />);
  const search = screen.getByLabelText('Search by brand or model');
  fireEvent.change(search, { target: { value: 'CO₂' } });
  fireEvent.click(await screen.findByRole('button', { name: /Hurricane/ }));
  expect(trigger().textContent).toContain('Hurricane');
  expect(machineService.applyMachineProfilePreset).not.toHaveBeenCalled();
  fireEvent.change(search, { target: { value: 'Sculpfun S9 Pro' } });
  expect(screen.getByText('No matching preset')).toBeTruthy();
  expect(screen.queryByTestId('machine-preset-apply')).toBeNull();
});

it.each(['', ' - ', 'a'])('returns no preset rows for a direct short query %j', (query) => {
  render(<MatchList query={query} presets={[preset('p2', 'ACMER P2')]}
    galvos={[{ id: 'pm', name: 'ACMER PM' }]} />);
  expect(screen.queryAllByText(/ACMER/)).toHaveLength(0);
});

it('keeps the picker and preview until the query has two searchable characters', async () => {
  vi.mocked(machineService.getMachineProfilePresetDiff).mockResolvedValueOnce([
    { field: 'bed_width_mm', old: '300', new: '420' },
  ]);
  show();
  await waitFor(() => expect(trigger().disabled).toBe(false));
  fireEvent.click(screen.getByTestId('machine-preset-preview'));
  expect(await screen.findByText('bed_width_mm')).toBeTruthy();
  const search = screen.getByLabelText('Search by brand or model');
  for (const value of ['a', ' a- ']) {
    fireEvent.change(search, { target: { value } });
    expect(trigger().textContent).toContain('ACMER P2');
    expect(screen.getByText('bed_width_mm')).toBeTruthy();
    expect(screen.queryByText('No matching preset')).toBeNull();
  }
  fireEvent.change(search, { target: { value: 'ac' } });
  expect(screen.queryByTestId('machine-preset-select')).toBeNull();
  expect(screen.queryByText('bed_width_mm')).toBeNull();
  expect(screen.getByRole('button', { name: /ACMER P2/ })).toBeTruthy();
});

it('finds the requested MK3 wattage without applying a similar model', async () => {
  vi.mocked(machineService.getMachineProfilePresets).mockResolvedValue(
    [8, 15, 20].map((watts) => preset(
      `algolaser_diy_kit_mk3_${watts}w`, `AlgoLaser DIY KIT MK3 ${watts}W`,
    )),
  );
  render(<MachinePresetPanel profile={profile} profileExists dirty={false} onApplied={vi.fn()} />);
  fireEvent.change(screen.getByLabelText('Search by brand or model'), {
    target: { value: 'AlgoLaser MK3 15W' },
  });
  fireEvent.click(await screen.findByRole('button', { name: /MK3 15W/ }));
  expect(trigger().textContent).toContain('AlgoLaser DIY KIT MK3 15W');
  expect(machineService.applyMachineProfilePreset).not.toHaveBeenCalled();
});

it.each(['ortur master 2 lu1-3', 'LU1-3', 'Ortur Laser Master 2 LU13', 'LU1 3'])(
  'finds only the original Laser Master 2 for %s', query => {
    const presets = [
      preset('ortur_lm2', 'Ortur Laser Master 2 (original)'),
      preset('ortur_lm2_s2', 'Ortur Laser Master 2 S2 (LU2-2 / LU2-4)'),
      preset('ortur_lm2_pro_s1', 'Ortur Laser Master 2 Pro S1'),
    ];
    render(<MatchList query={query} presets={presets} galvos={[]} onChoose={vi.fn()} search />);
    expect(screen.getAllByRole('button').map(button => button.textContent)).toEqual([
      expect.stringContaining('Ortur Laser Master 2 (original)'),
    ]);
  },
);

it.each(['LU1-30', 'LU1-3 Pro', 'S2 LU1-3', 'LU1-3 10W', 'Ortur Master 3 LU1-3'])(
  'keeps conflicting model and head constraints for %s', query => {
    render(<MatchList query={query} presets={[preset('ortur_lm2', 'Ortur Laser Master 2 (original)')]} galvos={[]} search />);
    expect(screen.queryByText('Ortur Laser Master 2 (original)')).toBeNull();
  },
);

it('suggests the available S1 heads for ACMSR S1 without choosing one', () => {
  const presets = usbFlatbedPresetCases.map(item => preset(item.presetId, item.name));
  const onChoose = vi.fn();
  render(<MatchList query="ACMSR S1" presets={presets} galvos={[]} onChoose={onChoose} search />);
  expect(screen.getAllByRole('button').map(button => button.textContent)).toEqual([
    expect.stringContaining('ACMER S1 2.5W'),
    expect.stringContaining('ACMER S1 3.5W'),
    expect.stringContaining('ACMER S1 6W'),
  ]);
  expect(onChoose).not.toHaveBeenCalled();
});

it.each(['S 16 watts', 'ACMER S 16W'])('keeps the wattage separate from the model number in %s', query => {
  render(<MatchList query={query} presets={[preset('acmer_s1_6w', 'ACMER S1 6W')]} galvos={[]} search />);
  expect(screen.queryByText('ACMER S1 6W')).toBeNull();
});

it('matches a bare wattage exactly without expanding it to larger or fractional values', async () => {
  vi.mocked(machineService.getMachineProfilePresets).mockResolvedValue(
    [5, 50, 5.5, 2.5].map(watts => preset(String(watts), `Sample ${watts}W`)),
  );
  render(<MachinePresetPanel profile={profile} profileExists dirty={false} onApplied={vi.fn()} />);
  fireEvent.change(screen.getByLabelText('Search by brand or model'), { target: { value: 'Sample 5' } });
  expect(await screen.findByText('Sample 5W')).toBeTruthy();
  expect(screen.getAllByRole('button', { name: /Sample/ })).toHaveLength(1);
});

it.each([
  ['laserpecker_slide', 'LaserPecker LP4 - 450 nm (Slide Extension)', 160, 300, 460800, 255, /160 x 300 mm.*460800.*S255.*M3031/],
  ['k40_smoothie_rear', 'K40 CO2 40W (OMTech K40+ Control Card, Smoothieware)', 300, 200, 115200, 1000, /rear-left origin.*Smoothieware.*115200/],
  ['k40_smoothie_front', 'K40 CO2 40W (Cohesion3D Mini, Smoothieware)', 300, 200, 115200, 1000, /front-left origin.*Smoothieware.*115200/],
] as const)('shows the connection and travel guidance for %s', async (key, name, width, height, baud, scale, expected) => {
  vi.mocked(machineService.getMachineProfilePresets).mockResolvedValue([{
    ...preset('example', name), guidance_key: key, advisory_text: 'fallback',
    bed_width_mm: width, bed_height_mm: height, default_baud_rate: baud, s_value_max: scale,
  }]);
  render(<MachinePresetPanel profile={profile} profileExists dirty={false} onApplied={vi.fn()} />);
  expect(await screen.findByText(expected)).toBeTruthy();
  expect(screen.queryByText(/GRBL|fallback/)).toBeNull();
});

it.each(['M2', 'M3'])('explains panel power for the K40 %s Nano', async (board) => {
  vi.mocked(machineService.getMachineProfilePresets).mockResolvedValue([{
    ...preset(`k40_lihuiyu_${board.toLowerCase()}_nano`, `K40 CO2 40W (Lihuiyu ${board} Nano)`),
    guidance_key: 'k40_nano', firmware_type: 'lihuiyu', advisory_text: 'fallback',
    bed_width_mm: 300, bed_height_mm: 200,
  }]);
  render(<MachinePresetPanel profile={profile} profileExists dirty={false} onApplied={vi.fn()} />);
  expect(await screen.findByText(/300 x 200 mm, rear-left origin.*power on the machine panel/)).toBeTruthy();
  expect(screen.getByText(/Direct USB/)).toBeTruthy();
  expect(screen.queryByText(/S1000|GRBL/)).toBeNull();
});

it.each([
  ['K15Pro 10W', 'Carverall K15 Pro 10W'],
  ['LE1620', 'Genmitsu Jinsoku LE-1620 5.5W'],
  ['Carverall K15 Pro 12', 'Carverall K15 Pro 12W'],
  ['Carverall A1 IR', 'Carverall A1 Pro 1W IR'],
  ['Carverall JL9', 'Carverall X1 Pro (JL9) 20W'],
  ['Genmitsu LE-1620', 'Genmitsu Jinsoku LE-1620 5.5W'],
  ['BlazeX M3 Pro 10', 'BlazeX M3 Pro (10W)'],
  ['BlazeX M2 IR', 'BlazeX M2 Pro (1W IR)'],
  ['VMS Tech LX2b', 'K40 CO2 40W (VMS Tech LX2b)'],
  ['K40 CO₂ MG3', 'K40 CO2 40W (Awesome Tech Mini Gerbil 3, MG3)'],
  ['Genmitsu 3020 V2 5.5', 'Genmitsu 3020-PRO MAX V2 (5.5W laser)'],
  ['AlgoLaser MK3 15', 'AlgoLaser DIY KIT MK3 15W'],
  ['Mecpow X4 Pro 22', 'Mecpow X4 Pro 22W'],
  ['Genmitsu Kiosk 5', 'Genmitsu Kiosk 5W'],
  ['Kiosk 2.5', 'Genmitsu Kiosk 2.5W'],
  ['ACMER S1 3,5', 'ACMER S1 3.5W'],
  ['Genmitsu Kiosk 5W', 'Genmitsu Kiosk 5W'],
  ['Kiosk 2,5 W', 'Genmitsu Kiosk 2.5W'],
  ['LONGER Ray5 Mini 2.5W', 'Longer Ray5 mini / Ray5 miniS (2.5W / 3.5W)'],
  ['Ray5 miniS 3,5 W', 'Longer Ray5 mini / Ray5 miniS (2.5W / 3.5W)'],
  ['Ray5 Mini 5.5W', 'Longer Ray5 miniS (5.5W / 10W)'],
  ['Ray5 miniS 10W', 'Longer Ray5 miniS (5.5W / 10W)'],
  ['Kiosk 2.5 watts', 'Genmitsu Kiosk 2.5W'],
  ['S 1 6watts', 'ACMER S1 6W'],
  ['NEJE Max 4 V2+', 'NEJE Max 4 V2+ Extended (720 x 1030 mm)'],
  ['ACMER S1 6W', 'ACMER S1 6W'],
  ['ACMSR S1 3.5 watts', 'ACMER S1 3.5W'],
  ['ELIDOR Z6 12W', 'ELIDOR Z6 12W'],
])('finds only the requested variant for %s', async (query, name) => {
  vi.mocked(machineService.getMachineProfilePresets).mockResolvedValue(
    usbFlatbedPresetCases.map((item) => preset(item.presetId, item.name)),
  );
  render(<MachinePresetPanel profile={profile} profileExists dirty={false} onApplied={vi.fn()} />);
  fireEvent.change(screen.getByLabelText('Search by brand or model'), { target: { value: query } });
  expect(await screen.findByText(name)).toBeDefined();
  expect(screen.getAllByText(i18n.t('dialog.onboarding.motion_gantry'))).toHaveLength(1);
  expect(machineService.applyMachineProfilePreset).not.toHaveBeenCalled();
});

it.each([
  ['GM 30 Pro', ['standard', 'MOPA']],
  ['GM30 Pro non-MOPA', ['standard']],
  ['Monport GM30 Pro MOPA 30W', ['MOPA']],
  ['GM30 60W', []],
  ['GM30 Pro 150 mm', ['standard']],
  ['GM30 150 mm MOPA', []],
] as const)('keeps the source and field distinct for %s', (query, expected) => {
  const onChoose = vi.fn();
  const presets = [
    preset('monport_gm30_pro', 'Monport GM30 Pro (30W standard fiber, 150 mm)'),
    preset('monport_gm_pro_mopa', 'Monport GM Pro MOPA (GM30 / GM60 Pro, 110 mm)'),
  ];
  render(<MatchList query={query} presets={presets} galvos={[]} search onChoose={onChoose} />);
  expect(screen.queryAllByRole('button').map(b => b.textContent)).toEqual(
    expected.map(label => expect.stringContaining(label)),
  );
  expect(onChoose).not.toHaveBeenCalled();
});

it('offers the matching E3 layout instead of the combined legacy preset', () => {
  const presets = [
    preset('xlaserlab_e3', 'XLaserlab E3 UV (legacy 7W / 10W, 150 mm)'),
    preset('xlaserlab_e3_10w_150mm', 'XLaserlab E3 UV (10W, 150 mm field, lens B)'),
    preset('xlaserlab_e3_7w_150mm', 'XLaserlab E3 UV (7W, 150 mm field, lens B)'),
  ];
  render(<MatchList query="E3 10W" presets={presets} galvos={[]} search onChoose={vi.fn()} />);
  expect(screen.getAllByRole('button').map(b => b.textContent)).toEqual([expect.stringContaining('10W, 150')]);
});

it('requires a separate LEF01 axes check after reviewing the device file and on profile change', async () => {
  const id = 'loklik_iengrave_10w';
  vi.mocked(machineService.getMachineProfilePresets).mockResolvedValue([
    { ...preset(id, 'LOKLiK'), origin: 'top_left', bed_width_mm: 300, bed_height_mm: 300 },
  ]);
  vi.mocked(machineService.getMachineProfilePresetDiff).mockResolvedValue([]);
  vi.mocked(machineService.pickDeviceFileImportPath).mockResolvedValue('LEF01.lbdev');
  vi.mocked(machineService.previewDeviceFileImport).mockResolvedValue({
    devices: [{ display_name: 'LEF01', source_file: 'LEF01.lbdev', importable: true, explicit_geometry: true,
      source_baud: 115200, source_auto_home: true,
      profile: { bed_width_mm: 300, bed_height_mm: 300, firmware_type: 'grbl', origin: 'bottom_left' } }],
  } as Awaited<ReturnType<typeof machineService.previewDeviceFileImport>>);
  const panel = (id: string) => <MachinePresetPanel profile={{ ...profile, id }} profileExists dirty={false} onApplied={vi.fn()} />;
  const view = render(panel('p1'));
  const check = await screen.findByRole('checkbox', { name: /both axis directions/ });
  const apply = screen.getByTestId('machine-preset-apply') as HTMLButtonElement;
  await act(async () => fireEvent.click(screen.getByTestId('machine-preset-preview')));
  expect(apply.disabled).toBe(true);
  fireEvent.click(check);
  expect(apply.disabled).toBe(false);
  fireEvent.click(screen.getByRole('button', { name: /Compare file/ }));
  expect(await screen.findByText(/Bottom Left.*Different origin/)).toBeTruthy();
  expect(screen.getByText('⚠ 115200')).toBeTruthy();
  expect(screen.getByText('⚠ Not checked')).toBeTruthy();
  expect(screen.getByText('⚠ On')).toBeTruthy();
  expect(screen.getByText('921600')).toBeTruthy();
  expect(apply.disabled).toBe(true);
  expect(machineService.applyMachineProfilePreset).not.toHaveBeenCalled();
  vi.mocked(machineService.previewDeviceFileImport).mockResolvedValueOnce({
    devices: [{ display_name: 'iEngrave LEF02', source_file: 'LEF01.lbdev', importable: true, explicit_geometry: true,
      profile: { bed_width_mm: 300, bed_height_mm: 300, firmware_type: 'grbl', origin: 'top_left' } }],
  } as Awaited<ReturnType<typeof machineService.previewDeviceFileImport>>);
  fireEvent.click(screen.getByRole('button', { name: /Compare file/ }));
  expect(await screen.findByText(/Cannot verify LEF01/)).toBeTruthy();
  fireEvent.click(check);
  let cancel!: () => void;
  vi.mocked(machineService.pickDeviceFileImportPath).mockReturnValueOnce(new Promise(resolve => {
    cancel = () => resolve(null);
  }));
  fireEvent.click(screen.getByRole('button', { name: /Compare file/ }));
  view.rerender(panel('p2'));
  await act(async () => cancel());
  expect((screen.getByRole('checkbox', { name: /both axis directions/ }) as HTMLInputElement).checked).toBe(false);
  expect(apply.disabled).toBe(true);
});

it('previews 10W E3 pulse timing offline and invalidates it on edit', async () => {
  vi.mocked(machineService.getMachineProfilePresets).mockResolvedValue([
    preset('xlaserlab_e3_10w_70mm', 'E3 10W'),
  ]);
  vi.mocked(machineService.previewE3Timing).mockResolvedValueOnce([{ period_ticks: 1200, high_ticks: 240 }, 0])
    .mockRejectedValueOnce('pulse_too_long');
  render(<MachinePresetPanel profile={profile} profileExists dirty={false} onApplied={vi.fn()} />);
  fireEvent.click(await screen.findByText(/Offline checks only/));
  expect(machineService.previewE3Timing).not.toHaveBeenCalled();
  const preview = screen.getByRole('button', { name: /Preview · Q/ });
  fireEvent.click(preview);
  expect(await screen.findByText(/1200 \/ 240/)).toBeTruthy();
  expect(screen.getByText(/Pulse duty .*20.00%/)).toBeTruthy();
  expect(machineService.previewE3Timing).toHaveBeenCalledWith(40, 5, 0);
  fireEvent.change(screen.getByRole('spinbutton', { name: /Frequency/ }), { target: { value: '200' } });
  expect(screen.queryByText(/1200 \/ 240/)).toBeNull();
  fireEvent.click(preview);
  expect((await screen.findByRole('alert')).textContent).toContain('90%');
  expect(machineService.applyMachineProfilePreset).not.toHaveBeenCalled();
});

it('shows the peak and RMS deviations for each E3 lens grid and clears them on a bad file', async () => {
  vi.mocked(machineService.getMachineProfilePresets).mockResolvedValue([
    preset('xlaserlab_e3_10w_150mm', 'E3 10W'),
  ]);
  vi.mocked(machineService.inspectE3Lens).mockResolvedValueOnce({
    field_mm: 150, grids: [3], deviations: [{
      peak_mm: 0.75, rms_mm: 0.25, peak_xy_mm: [-70, 70], peak_delta_mm: [0, -0.75],
      tiles_mm: [0.75, 0, 0, 0, 0, 0, 0, 0, 0],
    }],
  });
  render(<MachinePresetPanel profile={profile} profileExists dirty={false} onApplied={vi.fn()} />);
  fireEvent.click(await screen.findByText(/Offline checks only/));
  const field = screen.getByLabelText(/Check lens file only/);
  const file = { name: 'lens.cor', size: 2, arrayBuffer: async () => Uint8Array.of(1, 2).buffer };
  fireEvent.change(field, { target: { files: [file] } });
  expect(await screen.findByText(/RMS 0.2500/)).toBeTruthy();
  expect(screen.getByText(/max 0.7500/)).toBeTruthy();
  expect(screen.getByText(/Δ .*−?0.7500/)).toBeTruthy();
  expect(machineService.inspectE3Lens).toHaveBeenCalledWith([1, 2], 150);
  fireEvent.change(field, { target: { files: [{ ...file, name: 'lens.txt' }] } });
  expect(screen.queryByText(/RMS 0.2500/)).toBeNull();
  expect(machineService.inspectE3Lens).toHaveBeenCalledTimes(1);
  expect(machineService.applyMachineProfilePreset).not.toHaveBeenCalled();
});

it('previews only known X1 absolute heights without applying a profile', async () => {
  vi.mocked(machineService.getMachineProfilePresets).mockResolvedValue([
    preset('mecpow_x1_galvo', 'Mecpow X1'),
  ]);
  render(<MachinePresetPanel profile={profile} profileExists dirty={false} onApplied={vi.fn()} />);
  fireEvent.click(await screen.findByText(/Mecpow X1 focus preview/));
  const input = screen.getByRole('spinbutton', { name: /Material height/ });
  expect(screen.getByText(/100 motor steps/)).toBeTruthy();
  fireEvent.change(input, { target: { value: '50' } });
  expect(screen.getByText(/500 motor steps/)).toBeTruthy();
  for (const value of ['80.1', '0', '-1', '1.23', '']) {
    fireEvent.change(input, { target: { value } });
    expect(screen.queryByText(/motor steps/)).toBeNull();
  }
  expect(machineService.applyMachineProfilePreset).not.toHaveBeenCalled();
});
