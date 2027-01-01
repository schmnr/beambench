import { describe, it, expect, vi, afterEach } from 'vitest';
import { act, render, screen, cleanup, fireEvent, waitFor, within } from '@testing-library/react';
import { invoke } from '@tauri-apps/api/core';
import { useMachineStore } from "../../../stores/machineStore";
import { open } from '@tauri-apps/plugin-dialog';
import '@testing-library/jest-dom/vitest';

import { MaterialLibrary } from '../MaterialLibrary.js';
import { useMaterialStore } from '../../../stores/materialStore.js';
import { useProjectStore } from '../../../stores/projectStore.js';
import { useNotificationStore } from '../../../stores/notificationStore.js';
import type { MaterialPreset } from '../../../types/material.js';
import type { Project } from '../../../types/project.js';
import { makeLayer, makeProject, makeRasterSettings, makeMachineProfile } from '../../../test-utils/projectFixtures.js';
import { defaultVectorSettings } from '../../../types/cutEntryDefaults';
import { withMaterialEntries } from '../../../utils/materialPresets';
import { chooseOptionByValue, optionLabels, selectedOptionLabel } from '../../../test-utils/selectHelpers';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null) }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn(), save: vi.fn() }));

const initialMaterialState = useMaterialStore.getState();
const initialProjectState = useProjectStore.getState();

function createProjectWithRasterLayer(): Project {
  return makeProject({
    metadata: {
      format_version: '1',
      app_version: 'test',
      project_id: 'p1',
      project_name: 'Test Project',
      created_at: '2026-03-25T00:00:00Z',
      modified_at: '2026-03-25T00:00:00Z',
    },
    workspace: {
      bed_width_mm: 300,
      bed_height_mm: 200,
      origin: 'top_left',
    },
    layers: [makeLayer({
      id: 'l1',
      name: 'Raster Layer',
      operation: 'fill',
      color_tag: '#ff0000',
      speed_mm_min: 1800,
      power_percent: 55,
      raster_settings: makeRasterSettings({
        mode: 'grayscale',
        scan_angle: 45,
        overscan_mm: 2,
        line_interval_mm: 0.1,
        flood_fill: true,
        angle_passes: 3,
        angle_increment_deg: 30,
      }),
      vector_settings: null,
    })],
    objects: [],
    assets: [],
  });
}

const samplePresets: MaterialPreset[] = [
  {
    id: 'p1',
    name: 'Plywood 3mm',
    material: 'Wood',
    thickness_mm: 3,
    operation: 'fill',
    speed_mm_min: 1000,
    power_percent: 50,
    passes: 1,
    dpi: 254,
    raster_mode: 'grayscale',
    line_interval_mm: 0.1,
    scan_angle: 45,
    bidirectional: true,
    overscan_mm: 2,
    flood_fill: true,
    angle_passes: 2,
    angle_increment_deg: 30,
    notes: '',
    category: '',
  },
  {
    id: 'p2',
    name: 'Acrylic 5mm',
    material: 'Zinc',
    thickness_mm: 5,
    operation: 'line',
    speed_mm_min: 800,
    power_percent: 60,
    passes: 2,
    notes: '',
    category: '',
  },
];

function seedStores(overrides?: {
  presets?: MaterialPreset[];
  savePreset?: ReturnType<typeof useMaterialStore.getState>['savePreset'];
  loadPresets?: ReturnType<typeof useMaterialStore.getState>['loadPresets'];
  deletePreset?: ReturnType<typeof useMaterialStore.getState>['deletePreset'];
  applyPreset?: ReturnType<typeof useMaterialStore.getState>['applyPreset'];
  project?: Project | null;
  selectedLayerId?: string | null;
}) {
  useMaterialStore.setState({
    ...useMaterialStore.getState(),
    presets: overrides?.presets ?? samplePresets,
    loadPresets: overrides?.loadPresets ?? vi.fn().mockResolvedValue(undefined),
    savePreset: overrides?.savePreset ?? vi.fn().mockResolvedValue(undefined),
    deletePreset: overrides?.deletePreset ?? vi.fn().mockResolvedValue(undefined),
    applyPreset: overrides?.applyPreset ?? vi.fn().mockResolvedValue(undefined),
  });
  useProjectStore.setState({
    ...useProjectStore.getState(),
    project: overrides?.project ?? null,
    selectedLayerId: overrides?.selectedLayerId ?? null,
  });
}

afterEach(() => {
  cleanup();
  useMaterialStore.setState(initialMaterialState, true);
  useProjectStore.setState(initialProjectState, true);
  vi.mocked(invoke).mockReset().mockResolvedValue(null);
  vi.mocked(open).mockReset();
});

describe('MaterialLibrary', () => {
  it('previews CLB without saving, then imports exactly the reviewed presets', async () => {
    seedStores();
    vi.mocked(open).mockResolvedValue('/materials.CLB');
    vi.mocked(invoke).mockResolvedValueOnce({
      presets: [samplePresets[0]],
      skipped: [{ name: 'Image preset', reason: 'Unsupported operation: Image' }],
    }).mockResolvedValueOnce([...samplePresets, { ...samplePresets[0], id: 'new-id' }]);
    render(<MaterialLibrary />);
    fireEvent.click(screen.getByTestId('import-presets'));
    const dialog = await screen.findByTestId('clb-import-review');
    expect(open).toHaveBeenCalledWith(expect.objectContaining({ filters: [{ name: 'JSON / CLB', extensions: ['json', 'clb'] }] }));
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenCalledWith('preview_clb_material_library', { path: '/materials.CLB' });
    expect(within(dialog).getByText('1 preset to import; 1 skipped')).toBeDefined();
    expect(within(dialog).getByText('Image preset: Unsupported operation: Image')).toBeDefined();
    fireEvent.click(within(dialog).getByRole('button', { name: 'Import' }));
    await waitFor(() => expect(screen.queryByTestId('clb-import-review')).toBeNull());
    expect(invoke).toHaveBeenLastCalledWith('import_reviewed_material_presets', { presets: [samplePresets[0]] });
    expect(useMaterialStore.getState().presets).toHaveLength(3);
  });

  it('cancels CLB review without changing the library', async () => {
    seedStores();
    vi.mocked(open).mockResolvedValue('/materials.clb');
    vi.mocked(invoke).mockResolvedValue({ presets: [samplePresets[0]], skipped: [] });
    render(<MaterialLibrary />);
    fireEvent.click(screen.getByTestId('import-presets'));
    const dialog = await screen.findByTestId('clb-import-review');
    fireEvent.click(within(dialog).getByRole('button', { name: 'Cancel' }));
    expect(screen.queryByTestId('clb-import-review')).toBeNull();
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(useMaterialStore.getState().presets).toEqual(samplePresets);
  });

  it('keeps the keyboard focus cycle inside the dialog', async () => {
    seedStores();
    vi.mocked(open).mockResolvedValue('/materials.clb');
    vi.mocked(invoke).mockResolvedValue({ presets: [samplePresets[0]], skipped: [] });
    render(<MaterialLibrary />);
    fireEvent.click(screen.getByTestId('import-presets'));
    const dialog = await screen.findByTestId('clb-import-review');
    await waitFor(() => expect(dialog.parentElement).toHaveFocus());
    const closeButton = within(dialog).getByRole('button', { name: 'Close' });
    fireEvent.keyDown(dialog, { key: 'Tab' });
    expect(document.activeElement).toBe(closeButton);
    expect(dialog.querySelector('summary')).toHaveAttribute('tabindex', '0');
    const importButton = within(dialog).getByRole('button', { name: 'Import' });
    act(() => importButton.focus());
    fireEvent.keyDown(importButton, { key: 'Tab' });
    expect(document.activeElement).toBe(closeButton);
    fireEvent.keyDown(closeButton, { key: 'Tab', shiftKey: true });
    expect(document.activeElement).toBe(importButton);
  });

  it('keeps a failed import open for retry without changing local presets', async () => {
    seedStores();
    vi.mocked(open).mockResolvedValue('/materials.clb');
    vi.mocked(invoke).mockResolvedValueOnce({ presets: [samplePresets[0]], skipped: [] })
      .mockRejectedValueOnce('Disk full');
    render(<MaterialLibrary />);
    fireEvent.click(screen.getByTestId('import-presets'));
    const dialog = await screen.findByTestId('clb-import-review');
    fireEvent.click(within(dialog).getByRole('button', { name: 'Import' }));
    await waitFor(() => expect(within(dialog).getByRole('alert').textContent).toContain('Disk full'));
    expect(useMaterialStore.getState().presets).toEqual(samplePresets);
    expect(within(dialog).getByRole('button', { name: 'Import' })).not.toBeDisabled();
  });

  it('disables import when the CLB contains only unsupported entries', async () => {
    seedStores();
    vi.mocked(open).mockResolvedValue('/materials.clb');
    vi.mocked(invoke).mockResolvedValue({ presets: [], skipped: [{ name: 'Tool', reason: 'Unsupported operation: Tool' }] });
    render(<MaterialLibrary />);
    fireEvent.click(screen.getByTestId('import-presets'));
    const dialog = await screen.findByTestId('clb-import-review');
    expect(within(dialog).getByRole('button', { name: 'Import' })).toBeDisabled();
    expect(invoke).toHaveBeenCalledTimes(1);
  });

  it('preserves JSON import and does nothing when the picker is cancelled', async () => {
    const loadPresets = vi.fn().mockResolvedValue(undefined);
    seedStores({ loadPresets });
    vi.mocked(open).mockResolvedValueOnce(null).mockResolvedValueOnce('/materials.json');
    render(<MaterialLibrary />);
    fireEvent.click(screen.getByTestId('import-presets'));
    await waitFor(() => expect(screen.getByTestId('import-presets')).not.toBeDisabled());
    expect(invoke).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId('import-presets'));
    await waitFor(() => expect(invoke).toHaveBeenCalledWith('import_material_presets', { path: '/materials.json' }));
    expect(screen.queryByTestId('clb-import-review')).toBeNull();
    expect(loadPresets).toHaveBeenCalledTimes(2); // Initial load and import reload.
  });

  it('renders preset list with names', () => {
    seedStores();
    render(<MaterialLibrary />);
    expect(screen.getByText('Plywood 3mm')).toBeDefined();
    expect(screen.getByText('Acrylic 5mm')).toBeDefined();
  });

  it('search filters presets', () => {
    seedStores();
    render(<MaterialLibrary />);
    const input = screen.getByPlaceholderText('Search materials...');
    fireEvent.change(input, { target: { value: 'Acrylic' } });
    expect(screen.queryByText('Plywood 3mm')).toBeNull();
    expect(screen.getByText('Acrylic 5mm')).toBeDefined();
  });

  it('apply calls applyPreset with selected layer', () => {
    const applyPreset = vi.fn();
    seedStores({ applyPreset, selectedLayerId: 'l1' });
    render(<MaterialLibrary />);
    fireEvent.click(screen.getAllByRole('button', { name: 'Apply' })[0]);
    expect(applyPreset).toHaveBeenCalledWith('p1', 'l1');
  });

  it('delete calls deletePreset', () => {
    const deletePreset = vi.fn();
    seedStores({ deletePreset });
    render(<MaterialLibrary />);
    fireEvent.click(screen.getAllByRole('button', { name: 'Delete' })[0]);
    expect(deletePreset).toHaveBeenCalledWith('p1');
  });

  it('offers Undo after a delete, and Undo saves the preset back unchanged', async () => {
    const deletePreset = vi.fn().mockResolvedValue(undefined);
    const savePreset = vi.fn().mockResolvedValue(true);
    seedStores({ deletePreset, savePreset });
    useNotificationStore.setState({ notifications: [] });
    render(<MaterialLibrary />);
    fireEvent.click(screen.getAllByRole('button', { name: 'Delete' })[0]);
    await waitFor(() => expect(useNotificationStore.getState().notifications).toHaveLength(1));
    const notice = useNotificationStore.getState().notifications[0];
    expect(notice.message).toBe(`Deleted ${samplePresets[0].name}`);
    expect(notice.actionLabel).toBe('Undo');
    notice.onAction?.();
    expect(savePreset).toHaveBeenCalledWith(samplePresets[0]);
  });

  it('opens a new preset in its editor with the name selected, clearing the search', async () => {
    const savePreset = vi.fn().mockResolvedValue(true);
    seedStores({ savePreset });
    render(<MaterialLibrary />);
    fireEvent.change(screen.getByPlaceholderText('Search materials...'), { target: { value: 'Acrylic' } });
    let created!: MaterialPreset;
    // The store reloads as part of a save; the new preset then sits last.
    savePreset.mockImplementation(async (preset: MaterialPreset) => {
      created = preset;
      useMaterialStore.setState({ presets: [...samplePresets, preset] });
      return true;
    });
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: /Add/ }));
    });
    expect(created).toBeDefined();
    const editor = await screen.findByTestId('material-preset-editor');
    const name = editor.querySelector('input') as HTMLInputElement;
    expect(name.value).toBe('New Preset');
    expect(document.activeElement).toBe(name);
    expect((screen.getByPlaceholderText('Search materials...') as HTMLInputElement).value).toBe('');
  });

  it('lists material groups in name order with a count, whatever order they were saved in', () => {
    seedStores({ presets: [...samplePresets].reverse() });
    render(<MaterialLibrary />);
    const groups = screen.getAllByTestId('material-group');
    expect(groups.map((group) => within(group).getByRole('heading').textContent)).toEqual(['Wood1', 'Zinc1']);
  });

  it('folds and unfolds a material group, and remembers it', () => {
    localStorage.clear();
    seedStores();
    const first = render(<MaterialLibrary />);
    const wood = screen.getByRole('button', { name: /Wood/ });
    expect(wood).toHaveAttribute('aria-expanded', 'true');
    fireEvent.click(wood);
    expect(wood).toHaveAttribute('aria-expanded', 'false');
    expect(screen.queryByText('Plywood 3mm')).toBeNull();
    expect(screen.getByText('Acrylic 5mm')).toBeInTheDocument();
    first.unmount();
    render(<MaterialLibrary />);
    expect(screen.queryByText('Plywood 3mm')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: /Wood/ }));
    expect(screen.getByText('Plywood 3mm')).toBeInTheDocument();
    localStorage.clear();
  });

  it('Collapse all folds every group, Expand all opens them, and a search shows matches in a folded group', () => {
    localStorage.clear();
    seedStores();
    render(<MaterialLibrary />);
    fireEvent.click(screen.getByRole('button', { name: 'Collapse all' }));
    expect(screen.queryByText('Plywood 3mm')).toBeNull();
    expect(screen.queryByText('Acrylic 5mm')).toBeNull();
    fireEvent.change(screen.getByPlaceholderText('Search materials...'), { target: { value: 'Acrylic' } });
    expect(screen.getByText('Acrylic 5mm')).toBeInTheDocument();
    fireEvent.change(screen.getByPlaceholderText('Search materials...'), { target: { value: '' } });
    fireEvent.click(screen.getByRole('button', { name: 'Expand all' }));
    expect(screen.getByText('Plywood 3mm')).toBeInTheDocument();
    expect(screen.getByText('Acrylic 5mm')).toBeInTheDocument();
    localStorage.clear();
  });

  it('duplicate preserves phase 4 raster fields', () => {
    const savePreset = vi.fn();
    seedStores({ savePreset });
    render(<MaterialLibrary />);

    fireEvent.click(screen.getAllByRole('button', { name: 'Duplicate' })[0]);

    expect(savePreset).toHaveBeenCalledWith(
      expect.objectContaining({
        name: 'Plywood 3mm (Copy)',
        dpi: 254,
        raster_mode: 'grayscale',
        line_interval_mm: 0.1,
        scan_angle: 45,
        bidirectional: true,
        overscan_mm: 2,
        flood_fill: true,
        angle_passes: 2,
        angle_increment_deg: 30,
      }),
    );
  });

  it('edit preserves hidden phase 4 raster fields', () => {
    const savePreset = vi.fn();
    seedStores({ savePreset });
    render(<MaterialLibrary />);

    fireEvent.click(screen.getAllByRole('button', { name: 'Edit' })[0]);
    fireEvent.change(screen.getByRole('textbox', { name: 'Name' }), { target: { value: 'Updated Preset' } });
    fireEvent.click(screen.getByText('Save'));

    expect(savePreset).toHaveBeenCalledWith(
      expect.objectContaining({
        id: 'p1',
        name: 'Updated Preset',
        dpi: 254,
        raster_mode: 'grayscale',
        line_interval_mm: 0.1,
        scan_angle: 45,
        bidirectional: true,
        overscan_mm: 2,
        flood_fill: true,
        angle_passes: 2,
        angle_increment_deg: 30,
      }),
    );
  });

  it('limits editable operations to current material modes', () => {
    seedStores();
    render(<MaterialLibrary />);

    expect(screen.getByTestId('operation-filter')).toBe(screen.getByRole('combobox', { name: 'Filter by operation' }));
    expect(optionLabels('Filter by operation')).toEqual(['All Ops', 'Line', 'Fill', 'Offset Fill', 'Image']);

    fireEvent.click(screen.getAllByRole('button', { name: 'Edit' })[0]);
    expect(screen.getByTestId('operation-select')).toBe(screen.getByRole('combobox', { name: 'Operation' }));
    expect(optionLabels('Operation')).toEqual(['Line', 'Fill', 'Offset Fill', 'Image']);
  });

  it('preserves an existing unsupported operation without offering it for new presets', () => {
    seedStores({
      presets: [
        {
          ...samplePresets[1],
          id: 'legacy-cut',
          operation: 'cut',
        },
      ],
    });
    render(<MaterialLibrary />);

    fireEvent.click(screen.getByRole('button', { name: 'Edit' }));
    expect(selectedOptionLabel('Operation')).toBe('Cut (existing)');
    expect(optionLabels('Operation')).toEqual(['Line', 'Fill', 'Offset Fill', 'Image', 'Cut (existing)']);
  });

  it('keeps the editor open when saving fails', async () => {
    const savePreset = vi.fn().mockResolvedValue(false);
    seedStores({ savePreset });
    render(<MaterialLibrary />);

    fireEvent.click(screen.getAllByRole('button', { name: 'Edit' })[0]);
    fireEvent.change(screen.getByRole('textbox', { name: 'Name' }), { target: { value: 'Updated Preset' } });
    fireEvent.click(screen.getByText('Save'));

    expect(savePreset).toHaveBeenCalledOnce();
    expect(await screen.findByDisplayValue('Updated Preset')).toBeDefined();
    expect(screen.getByText('Cancel')).toBeDefined();
  });

  it('create from layer captures phase 4 raster fields', () => {
    const savePreset = vi.fn();
    seedStores({
      savePreset,
      project: createProjectWithRasterLayer(),
      selectedLayerId: 'l1',
    });
    render(<MaterialLibrary />);

    fireEvent.click(screen.getByTestId('create-from-layer'));

    expect(savePreset).toHaveBeenCalledWith(
      expect.objectContaining({
        operation: 'fill',
        speed_mm_min: 1800,
        power_percent: 55,
        passes: 1,
        dpi: 254,
        raster_mode: null, // image-only field — null for fill layers
        line_interval_mm: 0.1,
        scan_angle: 45,
        bidirectional: true,
        overscan_mm: 2,
        flood_fill: true,
        angle_passes: 3,
        angle_increment_deg: 30,
        pass_through: null,
        halftone_cells_per_inch: null,
        halftone_angle_deg: null,
        newsprint_angle_deg: null,
        newsprint_frequency: null,
      }),
    );
  });

  it('captures every sub-layer and its complete settings without retaining entry IDs or references', () => {
    const savePreset = vi.fn();
    const project = createProjectWithRasterLayer();
    const first = project.layers[0].entries[0];
    first.power_min_percent = 12;
    first.air_assist = true;
    first.z_offset_mm = -1.2;
    first.gcode_prefix = 'M8';
    const second = { ...first, id: 'entry-two', operation: 'line' as const, output_enabled: false, raster_settings: null, vector_settings: { ...defaultVectorSettings(), kerf_offset_mm: 0.15, tab_count: 4, passes: 3 } };
    project.layers[0].entries.push(second);
    seedStores({ savePreset, project, selectedLayerId: 'l1' });
    render(<MaterialLibrary />);
    fireEvent.click(screen.getByTestId('create-from-layer'));
    const saved = savePreset.mock.calls[0][0] as MaterialPreset;
    expect(saved.entries).toHaveLength(2);
    expect(saved.entries![0]).toMatchObject({ power_min_percent: 12, air_assist: true, z_offset_mm: -1.2, gcode_prefix: 'M8', raster_settings: first.raster_settings });
    expect(saved.entries![1]).toMatchObject({ operation: 'line', output_enabled: false, vector_settings: second.vector_settings });
    expect(saved.entries![0]).not.toHaveProperty('id');
    first.raster_settings!.scan_angle = 99;
    expect(saved.entries![0].raster_settings!.scan_angle).toBe(45);
  });

  it('finds a recipe by operations used by its secondary sub-layers', async () => {
    const first = createProjectWithRasterLayer().layers[0].entries[0];
    const second = { ...first, id: 'entry-two', operation: 'line' as const, raster_settings: null, vector_settings: defaultVectorSettings() };
    const preset = withMaterialEntries(samplePresets[0], [first, second]);
    seedStores({ presets: [preset] });
    render(<MaterialLibrary />);
    await chooseOptionByValue('Filter by operation', 'line');
    expect(screen.getByText(preset.name)).toBeDefined();
    expect(screen.getByText('2 sub-layers')).toBeDefined();
  });

  it('retains the complete recipe when editing metadata or primary settings, including zero values', async () => {
    const project = createProjectWithRasterLayer();
    const first = project.layers[0].entries[0];
    first.power_min_percent = 8;
    first.air_assist = true;
    const second = { ...first, id: 'entry-two', vector_settings: null, z_offset_mm: -2 };
    const preset = withMaterialEntries({ ...samplePresets[0], thickness_mm: 0, power_percent: 0 }, [first, second]);
    preset.power_percent = 0;
    preset.entries![0].power_percent = 0;
    const savePreset = vi.fn().mockResolvedValue(true);
    seedStores({ savePreset, presets: [preset] });
    render(<MaterialLibrary />);
    fireEvent.click(screen.getByRole('button', { name: 'Edit' }));
    fireEvent.change(screen.getByRole('textbox', { name: 'Name' }), { target: { value: 'Complete recipe' } });
    fireEvent.click(screen.getByText('Save'));
    const saved = savePreset.mock.calls[0][0] as MaterialPreset;
    expect(saved.name).toBe('Complete recipe');
    expect(saved.thickness_mm).toBe(0);
    expect(saved.power_percent).toBe(0);
    expect(saved.entries).toEqual(preset.entries);
    await waitFor(() => expect(screen.queryByRole('textbox', { name: 'Name' })).toBeNull());
  });

  it('guards switching presets when the current edit is dirty', () => {
    seedStores();
    render(<MaterialLibrary />);

    fireEvent.click(screen.getAllByRole('button', { name: 'Edit' })[0]);
    fireEvent.change(screen.getByRole('textbox', { name: 'Name' }), { target: { value: 'Dirty Preset' } });
    fireEvent.click(screen.getAllByRole('button', { name: 'Edit' })[0]);

    expect(screen.getByText('Discard unsaved material preset changes?')).toBeDefined();
    expect(screen.getByDisplayValue('Dirty Preset')).toBeDefined();

    fireEvent.click(screen.getByRole('button', { name: 'Keep Editing' }));
    expect(screen.queryByText('Discard unsaved material preset changes?')).toBeNull();
    expect(screen.getByDisplayValue('Dirty Preset')).toBeDefined();
  });
});

describe('matching material settings', () => {
  const machine = useMachineStore.getState();
  afterEach(() => { cleanup(); useMachineStore.setState(machine, true); });

  it('reviews one thickness group and cancels before changing anything', async () => {
    const profile = makeMachineProfile();
    useMachineStore.setState({profiles:[profile],activeProfileId:profile.id});
    seedStores({project:makeProject(),presets:[samplePresets[0]]});
    vi.mocked(invoke).mockResolvedValueOnce({revision:'review', skipped:1, changes:[
      {customized:true,layer:'Interior', number:2, preset:'Test', previous:{speed:1000,minimum:0,power:50,passes:1},next:{speed:600,power:40,minimum:0,passes:2}},
    ]});
    render(<MaterialLibrary/>);
    fireEvent.click(screen.getByRole('button',{name:'Apply to matching layers'}));
    const review = await screen.findByTestId('material-match-review');
    expect(review.textContent).toContain('Interior #2');
    const checkbox = within(review).getByRole('checkbox', {name:/Interior/}) as HTMLInputElement;
    const confirm = within(review).getByRole('button',{name:'Apply'}) as HTMLButtonElement;
    expect(checkbox.checked).toBe(false);
    expect(confirm.disabled).toBe(true);
    fireEvent.click(checkbox);
    expect(confirm.disabled).toBe(false);
    fireEvent.click(within(review).getByRole('button',{name:'Cancel'}));
    expect(invoke).toHaveBeenCalledOnce();
    expect(invoke).toHaveBeenCalledWith('apply_matching_material',expect.objectContaining({ids:['p1'],reviewed:null}));
  });

  it('edits the second frequency without changing the first or offering BSL UV pulse width', async () => {
    const profile=makeMachineProfile({firmware_type:'bsl',galvo:{
      field_width_mm:110,field_height_mm:110,swap_xy:false,flip_x:false,flip_y:false,
      sources:[{id:'uv',name:'UV',kind:'uv',max_power_percent:100,frequency_khz_min:20,frequency_khz_max:100,default_frequency_khz:40}],
    }});
    useMachineStore.setState({profiles:[profile],activeProfileId:profile.id});
    const recipe=withMaterialEntries(samplePresets[0],[30,40].map(frequency_khz=>({
      ...makeLayer().entries[0],galvo:{source_id:'uv',frequency_khz},
    })));
    const savePreset=vi.fn().mockResolvedValue(true);
    seedStores({presets:[recipe],savePreset});
    render(<MaterialLibrary/>);
    fireEvent.click(screen.getByRole('button',{name:'Edit'}));
    const inputs=screen.getAllByLabelText('Frequency (kHz)');
    expect(inputs).toHaveLength(2);
    expect(screen.queryByText(/Q-Pulse Width/)).toBeNull();
    fireEvent.focus(inputs[1]);
    fireEvent.change(inputs[1],{target:{value:'50'}});
    fireEvent.blur(inputs[1]);
    await act(async()=>{fireEvent.click(screen.getByText('Save'));});
    const saved=savePreset.mock.calls[0][0] as MaterialPreset;
    expect(saved.entries?.map(e=>e.galvo?.frequency_khz)).toEqual([30,50]);
  });
});
