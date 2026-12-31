/**
 * Material library parity: every control, message and gate of the material
 * library must survive the stage 4 restyle with its name, test id and handler,
 * in both places the library is shown: the Materials tab of the library drawer
 * and the dockable `material` panel (side column and wide bottom dock). The
 * store calls are asserted with their exact arguments, so Apply to layer,
 * Add, Edit, Duplicate, Delete and From Layer send what they sent before.
 *
 * Queries go through `ui` below (role and accessible name, label, text or
 * test id), so the screen can be restyled without weakening this file.
 *
 * CLB import review dismissal, as recorded before the restyle:
 *   Escape closes unless an import is running, a backdrop click closes unless
 *   an import is running, Cancel closes (disabled while importing).
 */
import '@testing-library/jest-dom/vitest';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { invoke } from '@tauri-apps/api/core';
import { open, save } from '@tauri-apps/plugin-dialog';
import type { ReactElement } from 'react';

import { LibraryDrawer } from '../../layout/LibraryDrawer';
import { PanelHost, PANEL_COMPONENTS } from '../../../panels';
import { useMaterialStore } from '../../../stores/materialStore';
import { useProjectStore } from '../../../stores/projectStore';
import { useAppStore } from '../../../stores/appStore';
import { useMachineStore } from '../../../stores/machineStore';
import { useUiStore } from '../../../stores/uiStore';
import { useNotificationStore } from '../../../stores/notificationStore';
import {
  useConnectedLibraryStore,
  usePrintcutcarveLibraryStore,
} from '../../../stores/connectedLibraryStore';
import type { ClbImportReport, MaterialPreset } from '../../../types/material';
import type { Project } from '../../../types/project';
import {
  makeAppSettings,
  makeLayer,
  makeMachineProfile,
  makeProject,
  makeRasterSettings,
} from '../../../test-utils/projectFixtures';
import { newMaterialEntry, updateMaterialPrimary, withMaterialEntries } from '../../../utils/materialPresets';
import { displaySpeedToMmMin, formatSpeedForDisplay, speedUnitLabel } from '../../../utils/speedUnits';
import { displayToMm, labelWithUnit, lengthUnitLabel } from '../../../utils/lengthUnits';
import { chooseOptionByValue, optionLabels, selectedOptionLabel } from '../../../test-utils/selectHelpers';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null) }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn(), save: vi.fn() }));
vi.mock('../../panels/CraftgineerPanel', () => ({ CraftgineerPanel: () => <p>connected</p> }));
vi.mock('../../panels/ArtLibraryPanel', () => ({ ArtLibraryPanel: () => <p>Local art</p> }));

const initial = {
  material: useMaterialStore.getState(),
  project: useProjectStore.getState(),
  app: useAppStore.getState(),
  machine: useMachineStore.getState(),
  ui: useUiStore.getState(),
  notifications: useNotificationStore.getState(),
  cg: useConnectedLibraryStore.getState(),
  pcc: usePrintcutcarveLibraryStore.getState(),
};

// ---------------------------------------------------------------------------
// Queries. The one place that knows how a control is found.
// ---------------------------------------------------------------------------
const ui = {
  search: () => screen.getByRole('textbox', { name: 'Search materials...' }),
  /** A preset editor field, by its label. */
  field: (name: string) => screen.getByRole('textbox', { name }) as HTMLInputElement,
  queryField: (name: string) => screen.queryByRole('textbox', { name }),
  /** Every row action with this name, in list order. */
  rowActions: (name: string) => screen.getAllByRole('button', { name }),
  rowAction: (name: string) => screen.getByRole('button', { name }),
  button: (name: string) => screen.getByRole('button', { name }),
  /** Option labels of a select found by test id, in order. */
  options: (testId: string) => optionLabels(accessibleName(screen.getByTestId(testId))),
  /** The label the select currently shows. */
  selectedLabel: (testId: string) => selectedOptionLabel(accessibleName(screen.getByTestId(testId))),
  choose: async (testId: string, value: string) => {
    await chooseOptionByValue(accessibleName(screen.getByTestId(testId)), value);
  },
};

/** The accessible name of a themed Select trigger (its aria-labelledby text). */
function accessibleName(trigger: HTMLElement): string {
  const id = trigger.getAttribute('aria-labelledby') ?? '';
  return document.getElementById(id)?.textContent ?? '';
}

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------
const presets: MaterialPreset[] = [
  {
    id: 'p1', name: 'Plywood 3mm', material: 'Wood', thickness_mm: 3, operation: 'fill',
    speed_mm_min: 1000, power_percent: 50, passes: 1, notes: 'Mask first', category: '',
    dpi: 254, raster_mode: 'grayscale', line_interval_mm: 0.1, scan_angle: 45,
  },
  {
    id: 'p2', name: 'Plywood 6mm', material: 'Wood', thickness_mm: 6, operation: 'line',
    speed_mm_min: 600, power_percent: 80, passes: 2, notes: '', category: '',
  },
  {
    id: 'p3', name: 'Acrylic 5mm', material: 'Zinc', thickness_mm: 5, operation: 'line',
    speed_mm_min: 800, power_percent: 60, passes: 2, notes: '', category: '', device_profile: 'Diode 10W',
  },
];

function project(): Project {
  return makeProject({
    layers: [
      makeLayer({
        id: 'l1', name: 'Engrave', operation: 'fill', speed_mm_min: 1800, power_percent: 55,
        raster_settings: makeRasterSettings({ scan_angle: 45 }), vector_settings: null,
      }),
      makeLayer({ id: 'l2', name: 'Cut', operation: 'line', speed_mm_min: 300, power_percent: 90 }),
    ],
  });
}

const fns = () => ({
  loadPresets: vi.fn().mockResolvedValue(undefined),
  savePreset: vi.fn().mockResolvedValue(true),
  deletePreset: vi.fn().mockResolvedValue(undefined),
  applyPreset: vi.fn().mockResolvedValue(undefined),
});
let store: ReturnType<typeof fns>;

function seed(opts: {
  presets?: MaterialPreset[];
  project?: Project | null;
  selectedLayerId?: string | null;
  unit?: 'mm' | 'inches';
  time?: 'minutes' | 'seconds';
} = {}) {
  store = fns();
  useMaterialStore.setState({ presets: opts.presets ?? presets, ...store });
  useProjectStore.setState({
    project: opts.project === undefined ? null : opts.project,
    selectedLayerId: opts.selectedLayerId ?? null,
  });
  useAppStore.setState({
    settings: makeAppSettings({ display_unit: opts.unit ?? 'mm', speed_time_unit: opts.time ?? 'minutes' }),
  });
}

// ---------------------------------------------------------------------------
// Hosts
// ---------------------------------------------------------------------------
const MaterialPanel = PANEL_COMPONENTS.material;
const HOSTS: Array<[string, () => ReactElement]> = [
  ['library drawer', () => {
    useUiStore.setState({ libraryDrawerOpen: true, libraryDrawerTab: 'materials' });
    return <LibraryDrawer />;
  }],
  ['docked panel', () => (
    <PanelHost panelInstanceId="material" placement={{ kind: 'docked', zone: 'top-right' }}>
      <MaterialPanel />
    </PanelHost>
  )],
  ['bottom dock', () => (
    <PanelHost panelInstanceId="material" placement={{ kind: 'docked', zone: 'bottom' }}>
      <MaterialPanel />
    </PanelHost>
  )],
];

const ROW_ACTIONS = ['Apply', 'Duplicate', 'Edit', 'Delete'];

beforeEach(() => {
  vi.spyOn(crypto, 'randomUUID').mockReturnValue('00000000-0000-4000-8000-000000000001');
  const status = {
    account: { account: { id: 'maker', displayName: 'Maker' }, access: 'active' as const },
    remembered: false,
    walletUnavailable: false,
  };
  useConnectedLibraryStore.setState({ status });
  usePrintcutcarveLibraryStore.setState({ status });
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.mocked(invoke).mockReset().mockResolvedValue(null);
  vi.mocked(open).mockReset();
  vi.mocked(save).mockReset();
  useMaterialStore.setState(initial.material, true);
  useProjectStore.setState(initial.project, true);
  useAppStore.setState(initial.app, true);
  useMachineStore.setState(initial.machine, true);
  useUiStore.setState(initial.ui, true);
  useNotificationStore.setState(initial.notifications, true);
  useConnectedLibraryStore.setState(initial.cg, true);
  usePrintcutcarveLibraryStore.setState(initial.pcc, true);
});

describe.each(HOSTS)('Material library in the %s', (_host, host) => {
  const mount = () => render(host());

  it('loads presets once and shows the toolbar with an empty library', () => {
    seed({ presets: [] });
    mount();
    expect(store.loadPresets).toHaveBeenCalledTimes(1);
    expect(ui.search()).toHaveValue('');
    expect(screen.getByTestId('operation-filter')).toBe(screen.getByRole('combobox', { name: 'Filter by operation' }));
    expect(screen.queryByTestId('device-filter')).toBeNull();
    expect(ui.button('+ Add')).toBeEnabled();
    expect(screen.getByTestId('import-presets')).toHaveAccessibleName('Import');
    expect(screen.getByTestId('export-presets')).toHaveAccessibleName('Export');
    expect(screen.getByTestId('create-from-layer')).toHaveAccessibleName('From Layer');
    expect(screen.getByTestId('create-from-layer')).toBeDisabled();
    expect(screen.queryAllByTestId('material-group')).toHaveLength(0);
    expect(screen.getByText('No material presets yet.')).toBeInTheDocument();
  });

  it('groups by material, then by thickness, with each row and its four actions', () => {
    seed();
    mount();
    const groups = screen.getAllByTestId('material-group');
    expect(groups).toHaveLength(2);
    expect(within(groups[0]).getByText('Wood')).toBeInTheDocument();
    expect(within(groups[1]).getByText('Zinc')).toBeInTheDocument();
    // Wood has two thicknesses, so each gets a sub-heading; Zinc has one, so none.
    const woodThicknesses = within(groups[0]).getAllByTestId('thickness-group');
    expect(woodThicknesses).toHaveLength(2);
    expect(within(woodThicknesses[0]).getByText('3mm')).toBeInTheDocument();
    expect(within(woodThicknesses[1]).getByText('6mm')).toBeInTheDocument();
    expect(within(groups[1]).queryByText('5mm')).toBeNull();
    expect(within(woodThicknesses[0]).getByText('Plywood 3mm')).toBeInTheDocument();
    expect(within(woodThicknesses[0]).getByText(/Wood - 3mm \| Fill 1000 mm\/min 50%/)).toBeInTheDocument();
    expect(within(groups[1]).getByText(/Zinc - 5mm \| Line 800 mm\/min 60%/)).toBeInTheDocument();
    for (const name of ROW_ACTIONS) expect(ui.rowActions(name)).toHaveLength(3);
    // At rest no notice shows (the dirty-edit prompt appears only when switching with unsaved edits).
    expect(screen.queryByRole('status')).toBeNull();
    // The four actions are always visible on every row, not only on hover or focus.
    const actionGroups = screen.getAllByTestId('material-row-actions');
    expect(actionGroups).toHaveLength(3);
    for (const actions of actionGroups) {
      expect(actions.className).not.toMatch(/opacity-0|invisible|hidden/);
      expect(within(actions).getAllByRole('button').map((b) => b.getAttribute('aria-label'))).toEqual(ROW_ACTIONS);
      // One line at the narrow dock width: the name side shrinks and truncates,
      // the actions never shrink, and the row never wraps them under the name.
      const row = actions.parentElement!;
      expect(row.className).not.toMatch(/flex-wrap|flex-col/);
      expect(actions.className).toMatch(/\bshrink-0\b/);
      const name = actions.previousElementSibling as HTMLElement;
      expect(name.className).toMatch(/\bmin-w-0\b/);
      expect(name.className).toMatch(/\bflex-1\b/);
      expect(name.firstElementChild!.className).toMatch(/\btruncate\b/);
    }
  });

  it('search matches name or material', () => {
    seed();
    mount();
    fireEvent.change(ui.search(), { target: { value: 'acryl' } });
    expect(ui.search()).toHaveValue('acryl');
    expect(screen.queryByText('Plywood 3mm')).toBeNull();
    expect(screen.getByText('Acrylic 5mm')).toBeInTheDocument();
    fireEvent.change(ui.search(), { target: { value: 'WOOD' } });
    expect(screen.getByText('Plywood 3mm')).toBeInTheDocument();
    expect(screen.getByText('Plywood 6mm')).toBeInTheDocument();
    expect(screen.queryByText('Acrylic 5mm')).toBeNull();
    fireEvent.change(ui.search(), { target: { value: 'nothing like this' } });
    expect(screen.queryAllByTestId('material-group')).toHaveLength(0);
    expect(screen.getByText('No matching items.')).toBeInTheDocument();
  });

  it('operation filter offers every mode and filters by it', async () => {
    seed();
    mount();
    expect(ui.options('operation-filter')).toEqual(['All Ops', 'Line', 'Fill', 'Offset Fill', 'Image']);
    expect(ui.selectedLabel('operation-filter')).toBe('All Ops');
    await ui.choose('operation-filter', 'fill');
    expect(ui.selectedLabel('operation-filter')).toBe('Fill');
    expect(screen.getByText('Plywood 3mm')).toBeInTheDocument();
    expect(screen.queryByText('Plywood 6mm')).toBeNull();
    expect(screen.queryByText('Acrylic 5mm')).toBeNull();
    await ui.choose('operation-filter', 'all');
    expect(screen.getByText('Acrylic 5mm')).toBeInTheDocument();
  });

  it('device filter appears only with device presets and filters by device', async () => {
    seed();
    mount();
    expect(screen.getByTestId('device-filter')).toBe(screen.getByRole('combobox', { name: 'Filter by device' }));
    expect(ui.options('device-filter')).toEqual(['All Devices', 'Diode 10W']);
    expect(ui.selectedLabel('device-filter')).toBe('All Devices');
    await ui.choose('device-filter', 'Diode 10W');
    expect(screen.getByText('Acrylic 5mm')).toBeInTheDocument();
    expect(screen.queryByText('Plywood 3mm')).toBeNull();
  });

  it('Add saves a new preset with the defaults', async () => {
    seed();
    mount();
    // Add opens the new preset's editor once the save settles.
    await act(async () => {
      fireEvent.click(ui.button('+ Add'));
    });
    expect(store.savePreset).toHaveBeenCalledTimes(1);
    expect(store.savePreset).toHaveBeenCalledWith(withMaterialEntries({
      id: '00000000-0000-4000-8000-000000000001',
      name: 'New Preset',
      material: 'Custom',
      thickness_mm: 3.0,
      operation: 'line',
      speed_mm_min: 1000,
      power_percent: 50,
      passes: 1,
      notes: '',
      category: '',
    }, [newMaterialEntry()]));
  });

  it('Add on a galvo machine is disabled until a layer can seed it, and explains why', () => {
    seed();
    useMachineStore.setState({
      profiles: [makeMachineProfile({ id: 'g', name: 'Galvo laser', firmware_type: 'bsl' })],
      activeProfileId: 'g',
    });
    mount();
    const add = ui.button('+ Add');
    expect(add).toBeDisabled();
    expect(add).toHaveAttribute('title', 'Uses the first entry on the selected layer. Select a layer with a compatible source.');
    fireEvent.click(add);
    expect(store.savePreset).not.toHaveBeenCalled();
  });

  it('Edit shows every field with its unit, edits each one and saves exactly', async () => {
    seed();
    mount();
    fireEvent.click(ui.rowActions('Edit')[0]);
    expect(ui.field('Name')).toHaveValue('Plywood 3mm');
    expect(ui.field('Material')).toHaveValue('Wood');
    expect(ui.field('Thickness (mm)')).toHaveValue('3');
    expect(ui.field('Speed (mm/min)')).toHaveValue('1000');
    expect(ui.field('Power %')).toHaveValue('50');
    expect(ui.field('Passes')).toHaveValue('1');
    expect(ui.field('Notes')).toHaveValue('Mask first');
    expect(screen.getByRole('combobox', { name: 'Operation' })).toBe(screen.getByTestId('operation-select'));
    expect(ui.options('operation-select')).toEqual(['Line', 'Fill', 'Offset Fill', 'Image']);
    expect(ui.selectedLabel('operation-select')).toBe('Fill');

    fireEvent.change(ui.field('Name'), { target: { value: 'Birch 4mm' } });
    fireEvent.change(ui.field('Material'), { target: { value: 'Birch' } });
    fireEvent.change(ui.field('Thickness (mm)'), { target: { value: '4' } });
    await ui.choose('operation-select', 'line');
    fireEvent.change(ui.field('Speed (mm/min)'), { target: { value: '1200' } });
    fireEvent.change(ui.field('Power %'), { target: { value: '70' } });
    fireEvent.change(ui.field('Passes'), { target: { value: '3' } });
    fireEvent.change(ui.field('Notes'), { target: { value: 'No mask' } });
    fireEvent.click(ui.button('Save'));

    expect(store.savePreset).toHaveBeenCalledWith(updateMaterialPrimary({
      ...presets[0],
      name: 'Birch 4mm',
      material: 'Birch',
      thickness_mm: 4,
      operation: 'line',
      speed_mm_min: 1200,
      power_percent: 70,
      passes: 3,
      notes: 'No mask',
    }));
    await waitFor(() => expect(ui.queryField('Name')).toBeNull());
  });

  it('Save with blank fields uses zero thickness, original speed and power, and one pass', async () => {
    seed();
    mount();
    fireEvent.click(ui.rowActions('Edit')[0]);
    fireEvent.change(ui.field('Thickness (mm)'), { target: { value: '' } });
    fireEvent.change(ui.field('Speed (mm/min)'), { target: { value: '' } });
    fireEvent.change(ui.field('Power %'), { target: { value: '' } });
    fireEvent.change(ui.field('Passes'), { target: { value: '' } });
    fireEvent.click(ui.button('Save'));
    expect(store.savePreset).toHaveBeenCalledWith(updateMaterialPrimary({
      ...presets[0], thickness_mm: 0, speed_mm_min: 1000, power_percent: 50, passes: 1,
    }));
    await waitFor(() => expect(ui.queryField('Name')).toBeNull());
  });

  it('Edit keeps original power and speed for out-of-range inputs', async () => {
    seed();
    mount();
    fireEvent.click(ui.rowActions('Edit')[0]);
    fireEvent.change(ui.field('Speed (mm/min)'), { target: { value: '0' } });
    fireEvent.change(ui.field('Power %'), { target: { value: '150' } });
    fireEvent.change(ui.field('Passes'), { target: { value: '0' } });
    fireEvent.click(ui.button('Save'));
    expect(store.savePreset).toHaveBeenCalledWith(updateMaterialPrimary({
      ...presets[0], speed_mm_min: 1000, power_percent: 50, passes: 1,
    }));
    await waitFor(() => expect(ui.queryField('Name')).toBeNull());
  });

  it('Edit converts thickness and speed in inches per second', async () => {
    seed({ unit: 'inches', time: 'seconds' });
    mount();
    const thickness = labelWithUnit('Thickness', lengthUnitLabel('inches'));
    const speed = `Speed (${speedUnitLabel('inches', 'seconds')})`;
    fireEvent.click(ui.rowActions('Edit')[0]);
    expect(ui.field(thickness)).toHaveValue('0.1181');
    expect(ui.field(speed)).toHaveValue(formatSpeedForDisplay(1000, 'inches', 'seconds'));
    fireEvent.change(ui.field(thickness), { target: { value: '0.25' } });
    fireEvent.change(ui.field(speed), { target: { value: '1' } });
    fireEvent.click(ui.button('Save'));
    expect(store.savePreset).toHaveBeenCalledWith(updateMaterialPrimary({
      ...presets[0],
      thickness_mm: displayToMm(0.25, 'inches'),
      speed_mm_min: displaySpeedToMmMin(1, 'inches', 'seconds'),
    }));
    await waitFor(() => expect(ui.queryField(thickness)).toBeNull());
  });

  it('Edit leaves unchanged thickness and speed untouched by rounding', async () => {
    seed({ unit: 'inches', time: 'seconds' });
    mount();
    fireEvent.click(ui.rowActions('Edit')[0]);
    fireEvent.click(ui.button('Save'));
    expect(store.savePreset).toHaveBeenCalledWith(updateMaterialPrimary({
      ...presets[0],
      thickness_mm: 3,
      speed_mm_min: 1000,
    }));
    await waitFor(() => expect(ui.queryField('Name')).toBeNull());
  });

  it.each([
    [6, 'inches'],
    [3.175, 'mm'],
  ] as const)('renaming a %s mm preset in %s keeps the matching group', async (mm, unit) => {
    const pair = presets.slice(0, 2).map(p => ({ ...p, thickness_mm: mm }));
    const profile = makeMachineProfile();
    useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id });
    seed({ unit, presets: pair, project: makeProject({ material_height_mm: mm }) });
    mount();
    fireEvent.click(ui.rowActions('Edit')[0]);
    fireEvent.change(ui.field('Name'), { target: { value: 'Renamed' } });
    fireEvent.click(ui.button('Save'));
    await waitFor(() => expect(ui.queryField('Name')).toBeNull());
    const saved = store.savePreset.mock.calls[0][0];
    expect(saved).toMatchObject({ name: 'Renamed', thickness_mm: mm });
    act(() => useMaterialStore.setState({ presets: [saved, pair[1]] }));
    expect(ui.button('Apply to matching layers')).toBeEnabled();
  });

  it('keeps precise typed thickness and original speed across unit changes', async () => {
    seed({ unit: 'inches', time: 'seconds' });
    mount();
    fireEvent.click(ui.rowActions('Edit')[0]);
    fireEvent.change(ui.field('Thickness (in)'), { target: { value: '0.125' } });
    act(() => useAppStore.setState({ settings: makeAppSettings({ display_unit: 'mm', speed_time_unit: 'minutes' }) }));
    expect(ui.field('Thickness (mm)')).toHaveValue('3.18');
    fireEvent.click(ui.button('Save'));
    expect(store.savePreset).toHaveBeenCalledWith(expect.objectContaining({ thickness_mm: 3.175, speed_mm_min: 1000 }));
    await waitFor(() => expect(ui.queryField('Name')).toBeNull());
  });

  it('restores the exact values when the original display text is retyped', async () => {
    seed({ unit: 'inches', time: 'seconds' });
    mount();
    fireEvent.click(ui.rowActions('Edit')[0]);
    for (const label of ['Thickness (in)', 'Speed (in/sec)']) {
      const input = ui.field(label);
      const original = input.value;
      fireEvent.change(input, { target: { value: '2' } });
      fireEvent.change(input, { target: { value: original } });
    }
    fireEvent.click(ui.button('Save'));
    expect(store.savePreset).toHaveBeenCalledWith(updateMaterialPrimary(presets[0]));
    await waitFor(() => expect(ui.queryField('Name')).toBeNull());
  });

  it('keeps typed speed across display changes and ignores invalid thickness', async () => {
    seed({ presets: [presets[1]], unit: 'inches', time: 'seconds' });
    mount();
    fireEvent.click(ui.rowAction('Edit'));
    fireEvent.change(ui.field('Speed (in/sec)'), { target: { value: '1.234' } });
    fireEvent.change(ui.field('Thickness (in)'), { target: { value: 'bad' } });
    act(() => useAppStore.setState({ settings: makeAppSettings({ display_unit: 'mm', speed_time_unit: 'minutes' }) }));
    expect(ui.field('Thickness (mm)')).toHaveValue('bad');
    fireEvent.click(ui.button('Save'));
    expect(store.savePreset).toHaveBeenCalledWith(expect.objectContaining({
      thickness_mm: 6, speed_mm_min: displaySpeedToMmMin(1.234, 'inches', 'seconds'),
    }));
    await waitFor(() => expect(ui.queryField('Name')).toBeNull());
  });

  it('keeps blank speed blank through a unit switch and saves the original speed', async () => {
    seed({ presets: [presets[1]] });
    mount();
    fireEvent.click(ui.rowAction('Edit'));
    fireEvent.change(ui.field('Speed (mm/min)'), { target: { value: '' } });
    act(() => useAppStore.setState({ settings: makeAppSettings({ display_unit: 'inches', speed_time_unit: 'seconds' }) }));
    expect(ui.field('Speed (in/sec)')).toHaveValue('');
    fireEvent.click(ui.button('Save'));
    expect(store.savePreset).toHaveBeenCalledWith(updateMaterialPrimary(presets[1]));
    await waitFor(() => expect(ui.queryField('Name')).toBeNull());
  });

  it('a recipe shows its sub-layer count in the row and the editor', () => {
    const recipe = withMaterialEntries({ ...presets[1], id: 'r', name: 'Recipe' }, [
      { ...newMaterialEntry(), operation: 'line' },
      { ...newMaterialEntry(), operation: 'fill' },
    ]);
    seed({ presets: [recipe] });
    mount();
    expect(screen.getByText('2 sub-layers')).toBeInTheDocument();
    fireEvent.click(ui.rowAction('Edit'));
    expect(screen.getByText('2 sub-layers')).toBeInTheDocument();
    expect(ui.field('Name')).toHaveValue('Recipe');
  });

  it('Edit offers an existing unsupported operation without offering it for new presets', () => {
    seed({ presets: [{ ...presets[1], operation: 'cut' }] });
    mount();
    fireEvent.click(ui.rowAction('Edit'));
    expect(ui.selectedLabel('operation-select')).toBe('Cut (existing)');
    expect(ui.options('operation-select')).toEqual(['Line', 'Fill', 'Offset Fill', 'Image', 'Cut (existing)']);
  });

  it('a failed save keeps the editor open', async () => {
    seed();
    store.savePreset.mockResolvedValue(false);
    mount();
    fireEvent.click(ui.rowActions('Edit')[0]);
    fireEvent.change(ui.field('Name'), { target: { value: 'Kept' } });
    fireEvent.click(ui.button('Save'));
    await waitFor(() => expect(store.savePreset).toHaveBeenCalledTimes(1));
    expect(ui.field('Name')).toHaveValue('Kept');
  });

  it('Cancel closes the editor without saving', () => {
    seed();
    mount();
    fireEvent.click(ui.rowActions('Edit')[1]);
    expect(ui.field('Name')).toHaveValue('Plywood 6mm');
    fireEvent.click(ui.button('Cancel'));
    expect(ui.queryField('Name')).toBeNull();
    expect(store.savePreset).not.toHaveBeenCalled();
  });

  it('switching presets with unsaved edits asks first; Discard switches', () => {
    seed();
    mount();
    fireEvent.click(ui.rowActions('Edit')[0]);
    fireEvent.change(ui.field('Name'), { target: { value: 'Dirty' } });
    fireEvent.click(ui.rowActions('Edit')[0]); // Plywood 6mm, the first row still showing Edit
    expect(screen.getByRole('status')).toHaveTextContent('Discard unsaved material preset changes?');
    expect(ui.field('Name')).toHaveValue('Dirty');
    fireEvent.click(ui.button('Discard'));
    expect(screen.queryByText('Discard unsaved material preset changes?')).toBeNull();
    expect(ui.field('Name')).toHaveValue('Plywood 6mm');
    expect(store.savePreset).not.toHaveBeenCalled();
  });

  it('switching presets with unsaved edits; Keep Editing stays', () => {
    seed();
    mount();
    fireEvent.click(ui.rowActions('Edit')[0]);
    fireEvent.change(ui.field('Name'), { target: { value: 'Dirty' } });
    fireEvent.click(ui.rowActions('Edit')[0]);
    fireEvent.click(ui.button('Keep Editing'));
    expect(screen.queryByText('Discard unsaved material preset changes?')).toBeNull();
    expect(ui.field('Name')).toHaveValue('Dirty');
  });

  it('Duplicate saves a copy with a new id', () => {
    seed();
    mount();
    fireEvent.click(ui.rowActions('Duplicate')[0]);
    expect(store.savePreset).toHaveBeenCalledWith({
      ...presets[0],
      id: '00000000-0000-4000-8000-000000000001',
      name: 'Plywood 3mm (Copy)',
    });
  });

  it('Delete removes the preset at once, with no confirmation', () => {
    seed();
    mount();
    fireEvent.click(ui.rowActions('Delete')[2]);
    expect(store.deletePreset).toHaveBeenCalledTimes(1);
    expect(store.deletePreset).toHaveBeenCalledWith('p3');
  });

  it('Apply sends the preset to the selected layer', () => {
    seed({ project: project(), selectedLayerId: 'l2' });
    mount();
    fireEvent.click(ui.rowActions('Apply')[1]);
    expect(store.applyPreset).toHaveBeenCalledTimes(1);
    expect(store.applyPreset).toHaveBeenCalledWith('p2', 'l2');
  });

  it('Apply falls back to the first layer without a selection', () => {
    seed({ project: project() });
    mount();
    fireEvent.click(ui.rowActions('Apply')[0]);
    expect(store.applyPreset).toHaveBeenCalledWith('p1', 'l1');
  });

  it('Apply is disabled without a layer', () => {
    seed();
    mount();
    for (const apply of ui.rowActions('Apply')) expect(apply).toBeDisabled();
    fireEvent.click(ui.rowActions('Apply')[0]);
    expect(store.applyPreset).not.toHaveBeenCalled();
  });

  it('From Layer captures the selected layer', () => {
    const p = project();
    seed({ project: p, selectedLayerId: 'l1' });
    mount();
    fireEvent.click(screen.getByTestId('create-from-layer'));
    const layer = p.layers[0];
    const entry = layer.entries[0];
    expect(store.savePreset).toHaveBeenCalledWith(withMaterialEntries({
      id: '00000000-0000-4000-8000-000000000001',
      name: 'Engrave preset',
      material: 'Custom',
      thickness_mm: 3.0,
      operation: entry.operation,
      speed_mm_min: entry.speed_mm_min,
      power_percent: entry.power_percent,
      passes: entry.vector_settings?.passes ?? entry.raster_settings?.passes ?? 1,
      notes: '',
      category: '',
    }, layer.entries));
  });

  it('Export saves the library to the picked file', async () => {
    seed();
    vi.mocked(save).mockResolvedValue('/tmp/out.json');
    mount();
    fireEvent.click(screen.getByTestId('export-presets'));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith('export_material_presets', { path: '/tmp/out.json' }));
    expect(save).toHaveBeenCalledWith({
      filters: [{ name: 'JSON', extensions: ['json'] }],
      defaultPath: 'material-presets.json',
    });
    await waitFor(() => expect(useNotificationStore.getState().notifications.slice(-1)[0]?.message).toBe('Presets exported'));
  });

  it('Export does nothing when the picker is cancelled', async () => {
    seed();
    vi.mocked(save).mockResolvedValue(null);
    mount();
    fireEvent.click(screen.getByTestId('export-presets'));
    await waitFor(() => expect(save).toHaveBeenCalled());
    expect(invoke).not.toHaveBeenCalled();
  });

  it('JSON import reloads the library', async () => {
    seed();
    vi.mocked(open).mockResolvedValue('/m.json');
    mount();
    fireEvent.click(screen.getByTestId('import-presets'));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith('import_material_presets', { path: '/m.json' }));
    await waitFor(() => expect(store.loadPresets).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(screen.getByTestId('import-presets')).toBeEnabled());
  });
});

// ---------------------------------------------------------------------------
// CLB import review (a dialog over either host)
// ---------------------------------------------------------------------------
const multi = withMaterialEntries(
  { ...presets[1], id: 'r1', name: 'Two step', notes: 'Kept in notes: Frequency 20' },
  [
    { ...newMaterialEntry(), operation: 'line', speed_mm_min: 600, power_percent: 80, power_min_percent: 10, air_assist: true },
    { ...newMaterialEntry(), operation: 'fill', speed_mm_min: 3000, power_percent: 20, output_enabled: false },
  ],
);
const single: MaterialPreset = { ...presets[2], id: 'r2', name: 'Plain line', notes: '' };
const report: ClbImportReport = {
  presets: [multi, single],
  skipped: [
    { name: 'Image preset', reason: 'Unsupported operation: Image' },
    { name: 'Tool', reason: 'Unsupported operation: Tool' },
  ],
};

async function openReview(r: ClbImportReport = report) {
  seed();
  vi.mocked(open).mockResolvedValue('/lib.clb');
  vi.mocked(invoke).mockResolvedValueOnce(r);
  render(HOSTS[0][1]());
  fireEvent.click(screen.getByTestId('import-presets'));
  const dialog = await screen.findByRole('dialog', { name: 'Review CLB import' });
  expect(dialog).toBe(screen.getByTestId('clb-import-review'));
  expect(invoke).toHaveBeenCalledWith('preview_clb_material_library', { path: '/lib.clb' });
  return dialog;
}

describe('CLB import review', () => {
  it('lists every preset with its settings, the notice and every skipped entry', async () => {
    const dialog = await openReview();
    expect(within(dialog).getByText('2 presets to import; 2 skipped')).toBeInTheDocument();
    expect(within(dialog).getByText(/Only supported settings are imported/)).toBeInTheDocument();
    const summaries = Array.from(dialog.querySelectorAll('summary')).map((s) => s.textContent);
    expect(summaries).toEqual(['Two step (2 sub-layers)', 'Plain line (Line)']);
    expect(within(dialog).getByText('1. Line')).toBeInTheDocument();
    expect(within(dialog).getByText('2. Fill')).toBeInTheDocument();
    expect(within(dialog).getAllByText('Speed (mm/min)')).toHaveLength(3);
    expect(within(dialog).getByText('3000')).toBeInTheDocument();
    expect(within(dialog).getByText('Kept in notes: Frequency 20')).toBeInTheDocument();
    expect(within(dialog).getByText('Image preset: Unsupported operation: Image')).toBeInTheDocument();
    expect(within(dialog).getByText('Tool: Unsupported operation: Tool')).toBeInTheDocument();
    const skipped = within(dialog).getByTestId('clb-import-skipped');
    expect(within(skipped).getByText('Image preset: Unsupported operation: Image')).toBeInTheDocument();
    expect(within(skipped).getByText('Tool: Unsupported operation: Tool')).toBeInTheDocument();
    expect(within(dialog).getByRole('button', { name: 'Import' })).toBeEnabled();
    expect(within(dialog).getByRole('button', { name: 'Cancel' })).toBeEnabled();
  });

  it('imports exactly the reviewed presets and closes', async () => {
    const dialog = await openReview();
    vi.mocked(invoke).mockResolvedValueOnce([...presets, multi, single]);
    fireEvent.click(within(dialog).getByRole('button', { name: 'Import' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(invoke).toHaveBeenLastCalledWith('import_reviewed_material_presets', { presets: [multi, single] });
    expect(useMaterialStore.getState().presets).toHaveLength(5);
  });

  it('a failed import stays open with the error for a retry', async () => {
    const dialog = await openReview();
    vi.mocked(invoke).mockRejectedValueOnce('Disk full');
    fireEvent.click(within(dialog).getByRole('button', { name: 'Import' }));
    await waitFor(() => expect(within(dialog).getByRole('alert')).toHaveTextContent('Disk full'));
    expect(within(dialog).getByRole('button', { name: 'Import' })).toBeEnabled();
  });

  it('Import is disabled when nothing can be imported', async () => {
    const dialog = await openReview({ presets: [], skipped: report.skipped });
    expect(within(dialog).getByRole('button', { name: 'Import' })).toBeDisabled();
  });

  it('Cancel, Escape and a backdrop click each close it without importing', async () => {
    let dialog = await openReview();
    fireEvent.click(within(dialog).getByRole('button', { name: 'Cancel' }));
    expect(screen.queryByRole('dialog')).toBeNull();
    cleanup();

    dialog = await openReview();
    fireEvent.keyDown(dialog, { key: 'Escape' });
    expect(screen.queryByRole('dialog')).toBeNull();
    cleanup();

    await openReview();
    fireEvent.click(screen.getByTestId('clb-import-review-backdrop'));
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(invoke).not.toHaveBeenCalledWith('import_reviewed_material_presets', expect.anything());
  });

  it('cannot be dismissed while the import runs', async () => {
    const dialog = await openReview();
    let finish: (value: MaterialPreset[]) => void = () => {};
    vi.mocked(invoke).mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
    fireEvent.click(within(dialog).getByRole('button', { name: 'Import' }));
    expect(within(dialog).getByRole('button', { name: 'Cancel' })).toBeDisabled();
    expect(within(dialog).getByRole('button', { name: 'Import' })).toBeDisabled();
    fireEvent.keyDown(dialog, { key: 'Escape' });
    fireEvent.click(screen.getByTestId('clb-import-review-backdrop'));
    expect(screen.getByRole('dialog')).toBe(dialog);
    await act(async () => { finish(presets); });
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  });

  it('the toolbar Import stays disabled while the review is open', async () => {
    await openReview();
    expect(screen.getByTestId('import-presets')).toBeDisabled();
  });
});
