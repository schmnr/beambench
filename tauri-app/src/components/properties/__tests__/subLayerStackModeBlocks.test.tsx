/**
 * The sub-layer mode blocks (Raster / Fill, Image raster mode, Offset Fill,
 * the vector block, 3D Sliced and the galvo fields) drive the laser, so each
 * field commits exactly what it did before the stage 3 restyle: the same
 * value in mm and in inches, the same clamps, the same commit moment, and a
 * rejected value writes nothing. Number and checkbox lines were written
 * against the old markup first; the select lines follow the shared Select.
 */
import '@testing-library/jest-dom/vitest';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, screen, within } from '@testing-library/react';
import { SubLayerStack } from '../SubLayerStack';
import { useAppStore } from '../../../stores/appStore';
import { useMachineStore } from '../../../stores/machineStore';
import { useProjectStore } from '../../../stores/projectStore';
import { makeAppSettings, makeMachineProfile, makeRasterSettings, makeVectorSettings } from '../../../test-utils/projectFixtures';
import { defaultVectorSettings } from '../../../types/cutEntryDefaults';
import type { MachineProfile } from '../../../types/machine';
import type { Layer } from '../../../types/project';
import {
  bslProfile,
  depthMapLayer,
  fillLayer,
  galvoBsl,
  galvoJcz,
  imageLayer,
  lineLayer,
  offsetFillLayer,
  renderSurface,
  resetDesignStores,
  type Fixture,
} from '../../layout/__tests__/designModeParity/fixtures';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null), convertFileSrc: (p: string) => p }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));

afterEach(() => resetDesignStores());

const ENTRY = 'entry-1';
const INCHES = { display_unit: 'inches' } as const;

function layer(): Layer {
  return useProjectStore.getState().project!.layers[0];
}

/** Change the first entry of the fixture's layer before rendering. */
function withEntry(fixture: Fixture, patch: (entry: Layer['entries'][number]) => void): Fixture {
  return () => {
    fixture();
    patch(layer().entries[0]);
  };
}

async function show(fixture: Fixture, settings: Parameters<typeof makeAppSettings>[0] = {}) {
  useAppStore.setState({ settings: makeAppSettings(settings) });
  fixture();
  const updateCutEntry = vi.fn().mockResolvedValue(true);
  useProjectStore.setState({ updateCutEntry });
  await renderSurface(() => {}, <SubLayerStack layerId={layer().id} />);
  return updateCutEntry;
}

/** Type into a blur-committed number box and press Enter (or leave it). */
function type(field: HTMLElement, value: string, how: 'blur' | 'enter' = 'blur') {
  fireEvent.change(field, { target: { value } });
  if (how === 'enter') fireEvent.keyDown(field, { key: 'Enter' });
  else fireEvent.blur(field);
}

/** The themed Select named `name` inside `scope`: open it and click the option holding `value`. */
function pick(scope: HTMLElement, name: string, value: string) {
  fireEvent.click(within(scope).getByRole('combobox', { name }));
  const option = screen.getByRole('listbox').querySelector(`[role="option"][data-value="${value}"]`);
  if (!option) throw new Error(`No option ${value} in ${name}`);
  fireEvent.click(option);
}

/** The option texts and disabled flags of the themed Select named `name` inside `scope`. */
function options(scope: HTMLElement, name: string) {
  const trigger = within(scope).getByRole('combobox', { name });
  fireEvent.click(trigger);
  const found = within(screen.getByRole('listbox')).getAllByRole('option').map((o) => ({
    value: o.getAttribute('data-value'),
    text: o.textContent,
    disabled: o.getAttribute('aria-disabled') === 'true',
  }));
  fireEvent.keyDown(trigger, { key: 'Escape' });
  return found;
}

const lastPatch = (update: ReturnType<typeof vi.fn>) => update.mock.calls[update.mock.calls.length - 1][2];
const raster = () => screen.getByTestId(`raster-settings-${ENTRY}`);

describe('Raster block on a fill layer', () => {
  it('is a section headed "Raster"', async () => {
    await show(fillLayer);
    expect(within(raster()).getByRole('heading', { name: 'Raster' })).toBeInTheDocument();
  });

  it('Line Interval in mm commits on blur with the matching dpi', async () => {
    const update = await show(fillLayer);
    const field = screen.getByRole('spinbutton', { name: 'Line Interval (mm)' });
    fireEvent.change(field, { target: { value: '0.08' } });
    expect(update).not.toHaveBeenCalled();
    fireEvent.blur(field);
    expect(update).toHaveBeenCalledWith(layer().id, ENTRY, {
      raster_settings: { ...makeRasterSettings(), line_interval_mm: 0.08, dpi: 318 },
    });
  });

  it('Line Interval in inches converts to mm on Enter', async () => {
    const update = await show(fillLayer, INCHES);
    const field = screen.getByRole('spinbutton', { name: 'Line Interval (in)' });
    expect(field).toHaveValue(0.00394);
    expect(field).toHaveAttribute('step', '0.00004');
    type(field, '0.005', 'enter');
    const patch = lastPatch(update);
    expect(patch.raster_settings.line_interval_mm).toBeCloseTo(0.127, 6);
    expect(patch.raster_settings.dpi).toBe(200);
  });

  it('Line Interval below the minimum is raised to 0.01 mm; empty writes nothing', async () => {
    const update = await show(fillLayer);
    const field = screen.getByRole('spinbutton', { name: 'Line Interval (mm)' });
    type(field, '');
    expect(update).not.toHaveBeenCalled();
    type(field, '0.001');
    expect(lastPatch(update).raster_settings).toMatchObject({ line_interval_mm: 0.01, dpi: 2540 });
  });

  it('Lines per inch follows Line Interval and sets it, in mm and inches', async () => {
    let update = await show(withEntry(fillLayer, (e) => {
      e.raster_settings = { ...e.raster_settings!, line_interval_mm: 0.03 };
    }));
    const box = () => within(raster()).getByRole('spinbutton', { name: 'Lines per inch' });
    expect(box()).toHaveValue(846.7);
    type(box(), '254');
    expect(lastPatch(update).raster_settings).toMatchObject({ line_interval_mm: 0.1, dpi: 254 });
    type(box(), '1');
    expect(lastPatch(update).raster_settings).toMatchObject({ line_interval_mm: 10, dpi: 3 });
    resetDesignStores();
    update = await show(fillLayer, INCHES);
    type(box(), '508', 'enter');
    expect(lastPatch(update).raster_settings.line_interval_mm).toBeCloseTo(0.05, 9);
  });

  it('an image layer, 3D Sliced included, names the box DPI', async () => {
    const update = await show(imageLayer);
    type(within(raster()).getByRole('spinbutton', { name: 'DPI' }), '300');
    expect(lastPatch(update).raster_settings.line_interval_mm).toBeCloseTo(25.4 / 300, 6);
    expect(lastPatch(update).raster_settings.dpi).toBe(300);
    resetDesignStores();
    await show(depthMapLayer);
    expect(within(raster()).getByRole('spinbutton', { name: 'DPI' })).toBeInTheDocument();
    expect(within(raster()).queryByRole('spinbutton', { name: 'Lines per inch' })).toBeNull();
  });

  it('Dot width correction is offered on image sub-layers only, 3D Sliced included', async () => {
    await show(fillLayer);
    expect(within(raster()).queryByRole('spinbutton', { name: 'Dot width correction (mm)' })).toBeNull();
    resetDesignStores();
    let update = await show(depthMapLayer);
    const box = (unit = 'mm') => within(raster()).getByRole('spinbutton', { name: `Dot width correction (${unit})` });
    expect(box()).toHaveValue(0);
    type(box(), '0.025');
    expect(lastPatch(update).raster_settings.dot_width_correction_mm).toBe(0.025);
    type(box(), '5');
    expect(lastPatch(update).raster_settings.dot_width_correction_mm).toBe(1);
    resetDesignStores();
    update = await show(withEntry(imageLayer, (e) => {
      e.raster_settings = { ...e.raster_settings!, dot_width_correction_mm: 0.025 };
    }), INCHES);
    expect(box('in')).toHaveValue(0.00098);
    type(box('in'), '0.002', 'enter');
    expect(lastPatch(update).raster_settings.dot_width_correction_mm).toBeCloseTo(0.0508, 9);
  });

  it('Scan Angle commits on blur and is held to 0..360', async () => {
    const update = await show(fillLayer);
    const field = screen.getByRole('spinbutton', { name: 'Scan Angle (°)' });
    type(field, '45');
    expect(lastPatch(update).raster_settings.scan_angle).toBe(45);
    type(field, '400');
    expect(lastPatch(update).raster_settings.scan_angle).toBe(360);
  });

  it('Overscan in mm and inches, clamped to 20 mm', async () => {
    let update = await show(fillLayer);
    type(screen.getByRole('spinbutton', { name: 'Overscan (mm)' }), '5');
    expect(lastPatch(update).raster_settings.overscan_mm).toBe(5);
    type(screen.getByRole('spinbutton', { name: 'Overscan (mm)' }), '30');
    expect(lastPatch(update).raster_settings.overscan_mm).toBe(20);
    resetDesignStores();
    update = await show(fillLayer, INCHES);
    const field = screen.getByRole('spinbutton', { name: 'Overscan (in)' });
    expect(field).toHaveAttribute('step', '0.005');
    type(field, '0.1', 'enter');
    expect(lastPatch(update).raster_settings.overscan_mm).toBeCloseTo(2.54, 6);
  });

  it('Bidirectional writes the flipped flag', async () => {
    const update = await show(fillLayer);
    fireEvent.click(screen.getByRole('checkbox', { name: 'Bidirectional' }));
    expect(lastPatch(update).raster_settings.bidirectional).toBe(false);
  });

  it('Fill angles is the shared Select: cross-hatch, multiple and single', async () => {
    const update = await show(fillLayer);
    expect(options(raster(), 'Fill angles').map((o) => o.text)).toEqual(['Single angle', 'Cross-Hatch', 'Multiple angles']);
    pick(raster(), 'Fill angles', 'cross');
    expect(lastPatch(update).raster_settings).toMatchObject({ angle_passes: 2, angle_increment_deg: 90, crosshatch: true });
    pick(raster(), 'Fill angles', 'multiple');
    expect(lastPatch(update).raster_settings).toMatchObject({ angle_passes: 3, angle_increment_deg: 60, crosshatch: false });
  });

  it('Angle count keeps even spacing; Angle Increment is held to 0.001..359.999', async () => {
    const update = await show(withEntry(fillLayer, (e) => {
      e.raster_settings = makeRasterSettings({ angle_passes: 2, angle_increment_deg: 90, crosshatch: true });
    }));
    type(screen.getByRole('spinbutton', { name: 'Angle count' }), '4');
    expect(lastPatch(update).raster_settings).toMatchObject({ angle_passes: 4, angle_increment_deg: 45, crosshatch: false });
    type(screen.getByRole('spinbutton', { name: 'Angle Increment (°)' }), '400');
    expect(lastPatch(update).raster_settings).toMatchObject({ angle_passes: 2, angle_increment_deg: 359.999 });
    expect(screen.getByText(/Total sweeps/)).toBeInTheDocument();
  });
});

describe('Raster Mode on an image layer', () => {
  it('is the shared Select named "Mode" with every method in today\'s order', async () => {
    await show(imageLayer);
    expect(options(raster(), 'Mode').map((o) => [o.value, o.text, o.disabled])).toEqual([
      ['grayscale', 'Grayscale', false],
      ['threshold', 'Threshold', false],
      ['floyd_steinberg', 'Floyd-Steinberg', false],
      ['ordered_dither', 'Ordered Dither', false],
      ['stucki', 'Stucki', false],
      ['jarvis', 'Jarvis', false],
      ['sierra', 'Sierra', false],
      ['atkinson', 'Atkinson', false],
      ['halftone', 'Halftone', false],
      ['newsprint', 'Newsprint', false],
      ['sketch', 'Sketch', false],
      ['depth_map', '3D Sliced (Experimental)', false],
    ]);
  });

  it('a new mode keeps the other raster settings', async () => {
    const update = await show(imageLayer);
    pick(raster(), 'Mode', 'threshold');
    expect(update).toHaveBeenCalledWith(layer().id, ENTRY, { raster_settings: { ...makeRasterSettings(), mode: 'threshold' } });
  });

  it('choosing 3D Sliced on a gantry with no depth settings seeds four passes', async () => {
    const update = await show(imageLayer);
    pick(raster(), 'Mode', 'depth_map');
    expect(update).toHaveBeenCalledWith(layer().id, ENTRY, {
      raster_settings: { ...makeRasterSettings(), mode: 'depth_map', depth_layers: 4 },
    });
  });

  it('choosing 3D Sliced on a galvo seeds nothing', async () => {
    const update = await show(withEntry(imageLayer, () => {
      useMachineStore.setState({ profiles: [bslProfile()], activeProfileId: 'bsl' });
    }));
    pick(raster(), 'Mode', 'depth_map');
    expect(update).toHaveBeenCalledWith(layer().id, ENTRY, { raster_settings: { ...makeRasterSettings(), mode: 'depth_map' } });
  });

  it('a JCZ galvo enables Grayscale mode', async () => {
    await show(withEntry(imageLayer, (e) => {
      e.raster_settings = makeRasterSettings({ mode: 'grayscale' });
      useMachineStore.setState({ profiles: [makeMachineProfile({ id: 'jcz', firmware_type: 'jcz', galvo: { field_width_mm: 110, field_height_mm: 110, swap_xy: false, flip_x: false, flip_y: false, sources: [] } } as Partial<MachineProfile>)], activeProfileId: 'jcz' });
    }));
    const found = options(raster(), 'Mode');
    expect(found[0]).toEqual({ value: 'grayscale', text: 'Grayscale', disabled: false });
  });

  it('a galvo without grayscale support shows a saved Grayscale disabled with the unsupported suffix; it stays the shown value', async () => {
    const update = await show(withEntry(imageLayer, (e) => {
      e.raster_settings = makeRasterSettings({ mode: 'grayscale' });
      useMachineStore.setState({ profiles: [makeMachineProfile({ id: 'xtool-galvo', firmware_type: 'xtool_v2', galvo: { field_width_mm: 115, field_height_mm: 115, swap_xy: false, flip_x: false, flip_y: false, sources: [] } } as Partial<MachineProfile>)], activeProfileId: 'xtool-galvo' });
    }));
    const found = options(raster(), 'Mode');
    expect(found[0]).toEqual({ value: 'grayscale', text: 'Grayscale · Unsupported on this machine', disabled: true });
    expect(within(raster()).getByRole('combobox', { name: 'Mode' })).toHaveTextContent('Grayscale · Unsupported on this machine');
    fireEvent.click(within(raster()).getByRole('combobox', { name: 'Mode' }));
    fireEvent.click(within(screen.getByRole('listbox')).getByRole('option', { name: /^Grayscale/ }));
    expect(update).not.toHaveBeenCalled();
  });

  it('a saved 3D Sliced mode on a laser without the driver is disabled with the suffix', async () => {
    await show(withEntry(depthMapLayer, () => {
      useMachineStore.setState({ profiles: [makeMachineProfile({ id: 'pecker', firmware_type: 'laser_pecker' })], activeProfileId: 'pecker' });
    }));
    const found = options(raster(), 'Mode');
    expect(found[found.length - 1]).toEqual({ value: 'depth_map', text: '3D Sliced (Experimental) · Unsupported on this machine', disabled: true });
  });
});

describe('Offset Fill block', () => {
  const block = () => screen.getByTestId(`offset-fill-settings-${ENTRY}`);

  it('is a section headed with the mode name', async () => {
    await show(offsetFillLayer);
    expect(within(block()).getByRole('heading', { name: 'Offset Fill' })).toBeInTheDocument();
  });

  it('Line Interval and Lines per inch write the interval and dpi, in mm and inches', async () => {
    let update = await show(offsetFillLayer);
    type(within(block()).getByRole('spinbutton', { name: 'Line Interval (mm)' }), '0.2');
    expect(lastPatch(update).raster_settings).toMatchObject({ line_interval_mm: 0.2, dpi: 127 });
    type(within(block()).getByRole('spinbutton', { name: 'Lines per inch' }), '508');
    expect(lastPatch(update).raster_settings.dpi).toBe(508);
    expect(lastPatch(update).raster_settings.line_interval_mm).toBeCloseTo(0.05, 9);
    type(within(block()).getByRole('spinbutton', { name: 'Lines per inch' }), '5000');
    expect(lastPatch(update).raster_settings).toMatchObject({ line_interval_mm: 0.01, dpi: 2540 });
    resetDesignStores();
    update = await show(offsetFillLayer, INCHES);
    type(within(block()).getByRole('spinbutton', { name: 'Line Interval (in)' }), '0.01', 'enter');
    expect(lastPatch(update).raster_settings.line_interval_mm).toBeCloseTo(0.254, 6);
  });

  it('Grouping writes the chosen grouping mode', async () => {
    const update = await show(offsetFillLayer);
    expect(within(block()).getByRole('radiogroup', { name: 'Grouping' })).toBeInTheDocument();
    fireEvent.click(within(block()).getByLabelText('Fill shapes individually'));
    expect(update).toHaveBeenCalledWith(layer().id, ENTRY, {
      vector_settings: { ...makeVectorSettings(), offset_fill_grouping_mode: 'shapes_individually' },
    });
  });

  it('the unsupported placeholders stay disabled and explain themselves', async () => {
    await show(offsetFillLayer);
    expect(within(block()).getByRole('checkbox', { name: 'Bi-directional fill' })).toBeDisabled();
    expect(within(block()).getByRole('checkbox', { name: 'Cross-Hatch' })).toBeDisabled();
    expect(within(block()).getByRole('spinbutton', { name: 'Scan Angle (deg)' })).toBeDisabled();
    expect(within(block()).getAllByTitle('Not supported for Beam Bench Offset Fill yet')).toHaveLength(3);
  });
});

describe('Vector block', () => {
  const vector = () => screen.getByTestId(`vector-settings-${ENTRY}`);

  it('is a section headed "Vector"', async () => {
    await show(lineLayer);
    expect(within(vector()).getByRole('heading', { name: 'Vector' })).toBeInTheDocument();
  });

  it('Kerf Offset in mm and inches, held to -5..5 mm', async () => {
    let update = await show(lineLayer);
    type(screen.getByRole('spinbutton', { name: 'Kerf Offset (mm)' }), '0.5');
    expect(update).toHaveBeenCalledWith(layer().id, ENTRY, { vector_settings: { ...makeVectorSettings(), kerf_offset_mm: 0.5 } });
    type(screen.getByRole('spinbutton', { name: 'Kerf Offset (mm)' }), '-9');
    expect(lastPatch(update).vector_settings.kerf_offset_mm).toBe(-5);
    resetDesignStores();
    update = await show(lineLayer, INCHES);
    const field = screen.getByRole('spinbutton', { name: 'Kerf Offset (in)' });
    expect(field).toHaveAttribute('step', '0.001');
    type(field, '0.01', 'enter');
    expect(lastPatch(update).vector_settings.kerf_offset_mm).toBeCloseTo(0.254, 6);
  });

  it('Perforation, On and Off', async () => {
    let update = await show(lineLayer);
    fireEvent.click(screen.getByRole('checkbox', { name: 'Perforation' }));
    expect(lastPatch(update).vector_settings.perforation_enabled).toBe(true);
    resetDesignStores();
    update = await show(withEntry(lineLayer, (e) => { e.vector_settings = makeVectorSettings({ perforation_enabled: true }); }));
    type(screen.getByRole('spinbutton', { name: 'On (ms)' }), '20');
    expect(lastPatch(update).vector_settings.perforation_on_ms).toBe(20);
    type(screen.getByRole('spinbutton', { name: 'Off (ms)' }), '2000');
    expect(lastPatch(update).vector_settings.perforation_off_ms).toBe(1000);
  });

  it('starts new perforations in length units and edits the two lengths independently', async () => {
    const update = await show(withEntry(lineLayer, (e) => {
      e.vector_settings = { ...defaultVectorSettings(), perforation_enabled: true, kerf_offset_mm: 0.2 };
    }));
    const on = within(vector()).getByRole('spinbutton', { name: 'On (mm)' });
    expect(on).toHaveValue(1);
    type(on, '1.25', 'enter');
    expect(lastPatch(update).vector_settings).toMatchObject({
      perforation_lengths_mm: { on: 1.25, off: 1 }, kerf_offset_mm: 0.2,
    });
    type(within(vector()).getByRole('spinbutton', { name: 'Off (mm)' }), '0');
    expect(lastPatch(update).vector_settings.perforation_lengths_mm).toEqual({ on: 1, off: 0.001 });
  });

  it('edits inches in mm and switches to timing at the current speed without display rounding', async () => {
    const update = await show(withEntry(lineLayer, (e) => {
      e.speed_mm_min = 3000;
      e.vector_settings = makeVectorSettings({
        perforation_enabled: true, perforation_lengths_mm: { on: 2.54, off: 0.5 },
      });
    }), INCHES);
    expect(within(vector()).getByRole('spinbutton', { name: 'On (in)' })).toHaveValue(0.1);
    const off = within(vector()).getByRole('spinbutton', { name: 'Off (in)' });
    expect(off).toHaveValue(0.01969);
    type(off, '0.05');
    expect(lastPatch(update).vector_settings.perforation_lengths_mm).toEqual({ on: 2.54, off: 1.27 });
    pick(vector(), 'Perforation · Display Unit', 'ms');
    expect(lastPatch(update).vector_settings).toMatchObject({
      perforation_lengths_mm: null, perforation_on_ms: 50.8, perforation_off_ms: 10,
    });
  });

  it('converts both saved timings to physical lengths in one edit', async () => {
    const update = await show(withEntry(lineLayer, (e) => {
      e.speed_mm_min = 600;
      e.vector_settings = makeVectorSettings({
        perforation_enabled: true, perforation_on_ms: 100, perforation_off_ms: 25,
      });
    }), INCHES);
    expect(within(vector()).getByRole('spinbutton', { name: 'On (ms)' })).toHaveValue(100);
    pick(vector(), 'Perforation · Display Unit', 'in');
    expect(update).toHaveBeenCalledTimes(1);
    expect(lastPatch(update).vector_settings.perforation_lengths_mm).toEqual({ on: 1, off: 0.25 });
  });

  it('keeps tiny timed cuts editable when their lengths fall below the input resolution', async () => {
    const update = await show(withEntry(lineLayer, (e) => {
      e.speed_mm_min = 30;
      e.vector_settings = makeVectorSettings({ perforation_enabled: true, perforation_on_ms: 1 });
    }));
    expect(within(vector()).getByRole('combobox', { name: 'Perforation · Display Unit' })).toBeDisabled();
    type(within(vector()).getByRole('spinbutton', { name: 'On (ms)' }), '2');
    expect(lastPatch(update).vector_settings.perforation_on_ms).toBe(2);
  });

  it('offset fill: Offset Overlap in mm and inches, Offset Outward', async () => {
    let update = await show(offsetFillLayer);
    type(screen.getByRole('spinbutton', { name: 'Offset Overlap (mm)' }), '12');
    expect(lastPatch(update).vector_settings.offset_overlap_mm).toBe(10);
    fireEvent.click(screen.getByRole('checkbox', { name: 'Offset Outward' }));
    expect(lastPatch(update).vector_settings.offset_outward).toBe(true);
    resetDesignStores();
    update = await show(offsetFillLayer, INCHES);
    type(screen.getByRole('spinbutton', { name: 'Offset Overlap (in)' }), '0.02', 'enter');
    expect(lastPatch(update).vector_settings.offset_overlap_mm).toBeCloseTo(0.508, 6);
  });

  it('a galvo with saved perforation offers the amber "Disable Perforation" clean-up', async () => {
    const update = await show(withEntry(galvoBsl, (e) => { e.vector_settings = makeVectorSettings({ perforation_enabled: true, perforation_on_ms: 7 }); }));
    const disable = screen.getByRole('button', { name: 'Disable Perforation · Unsupported on this machine' });
    fireEvent.click(disable);
    expect(update).toHaveBeenCalledWith(layer().id, ENTRY, {
      vector_settings: { ...makeVectorSettings(), perforation_enabled: false, perforation_on_ms: 7 },
    });
  });
});

describe('3D Sliced fields (gantry)', () => {
  const depth = () => screen.getByTestId(`depth-map-settings-${ENTRY}`);

  it('is a section headed with the 3D Sliced mode name, with the hint verbatim', async () => {
    await show(depthMapLayer);
    expect(within(depth()).getByRole('heading', { name: '3D Sliced (Experimental)' })).toBeInTheDocument();
    expect(within(depth()).getByText('Lighter areas stay high. Darker areas are engraved more times. Depth depends on your material and settings, so test on scrap first.')).toBeInTheDocument();
  });

  it('Number of Passes keeps the start pass inside the new total', async () => {
    const update = await show(withEntry(depthMapLayer, (e) => { e.raster_settings = { ...e.raster_settings!, depth_start_layer: 3 }; }));
    type(screen.getByRole('spinbutton', { name: 'Number of Passes' }), '2');
    expect(lastPatch(update).raster_settings).toMatchObject({ depth_layers: 2, depth_start_layer: 2 });
  });

  it('Start at pass is held to 1..total; Angle Increment to 0..360', async () => {
    const update = await show(depthMapLayer);
    type(screen.getByRole('spinbutton', { name: 'Start at pass' }), '9');
    expect(lastPatch(update).raster_settings.depth_start_layer).toBe(4);
    type(screen.getByRole('spinbutton', { name: 'Angle Increment (°)' }), '30');
    expect(lastPatch(update).raster_settings.angle_increment_deg).toBe(30);
  });

  it('Negative Image and Enable cleanup pass', async () => {
    const update = await show(depthMapLayer);
    fireEvent.click(screen.getByRole('checkbox', { name: 'Negative Image' }));
    expect(lastPatch(update).raster_settings.invert).toBe(true);
    fireEvent.click(screen.getByRole('checkbox', { name: 'Enable cleanup pass' }));
    expect(lastPatch(update).raster_settings.depth_cleanup).toBeNull();
  });

  it('enabling cleanup on a gantry seeds the layer speed, interval and a capped power', async () => {
    const update = await show(withEntry(depthMapLayer, (e) => { e.raster_settings = { ...e.raster_settings!, depth_cleanup: null }; }));
    fireEvent.click(screen.getByRole('checkbox', { name: 'Enable cleanup pass' }));
    expect(lastPatch(update).raster_settings.depth_cleanup).toEqual({
      every_n_passes: 2, whole_image: false, speed_mm_min: 1000, power_percent: 25,
      frequency_khz: null, pulse_width_ns: null, line_interval_mm: 0.1,
    });
  });

  it('cleanup speed, power and line interval in mm, with their clamps', async () => {
    const update = await show(depthMapLayer);
    type(screen.getByRole('spinbutton', { name: 'Clean after # of passes' }), '3');
    expect(lastPatch(update).raster_settings.depth_cleanup.every_n_passes).toBe(3);
    type(screen.getByRole('spinbutton', { name: 'Cleanup speed (mm/min)' }), '1200');
    expect(lastPatch(update).raster_settings.depth_cleanup.speed_mm_min).toBe(1200);
    type(screen.getByRole('spinbutton', { name: 'Cleanup power (%)' }), '120');
    expect(lastPatch(update).raster_settings.depth_cleanup.power_percent).toBe(100);
    type(screen.getByRole('spinbutton', { name: 'Cleanup line interval (mm)' }), '0.2');
    expect(lastPatch(update).raster_settings.depth_cleanup.line_interval_mm).toBe(0.2);
    type(screen.getByRole('spinbutton', { name: 'Cleanup line interval (mm)' }), '50');
    expect(lastPatch(update).raster_settings.depth_cleanup.line_interval_mm).toBe(10);
  });

  it('cleanup speed and line interval in inches', async () => {
    const update = await show(depthMapLayer, INCHES);
    type(screen.getByRole('spinbutton', { name: 'Cleanup speed (in/min)' }), '100', 'enter');
    expect(lastPatch(update).raster_settings.depth_cleanup.speed_mm_min).toBeCloseTo(2540, 6);
    type(screen.getByRole('spinbutton', { name: 'Cleanup line interval (in)' }), '0.01', 'enter');
    expect(lastPatch(update).raster_settings.depth_cleanup.line_interval_mm).toBeCloseTo(0.254, 6);
  });

  it('the whole-image caution keeps its text and moves to the amber notice', async () => {
    await show(depthMapLayer);
    const notice = within(depth()).getByRole('status');
    expect(notice).toHaveTextContent('Cleanup includes white areas and backgrounds that were transparent before import.');
    expect(notice).toHaveClass('bg-bb-warning-bg');
    expect(notice).not.toHaveClass('bg-bb-error-bg');
  });
});

describe('3D Sliced cleanup on a galvo', () => {
  const galvoDepth: Fixture = () => {
    depthMapLayer();
    useMachineStore.setState({ profiles: [bslProfile()], activeProfileId: 'bsl' });
  };

  it('Cleanup frequency: empty means the layer frequency, clamped to the source, 0 rejected', async () => {
    const update = await show(withEntry(galvoDepth, (e) => { e.raster_settings!.depth_cleanup!.frequency_khz = 60; }));
    const field = screen.getByRole('spinbutton', { name: 'Cleanup frequency (kHz)' });
    expect(field).toHaveValue(60);
    type(field, '0');
    expect(update).not.toHaveBeenCalled();
    type(field, '5000');
    expect(lastPatch(update).raster_settings.depth_cleanup.frequency_khz).toBe(4000);
    type(field, '', 'enter');
    expect(lastPatch(update).raster_settings.depth_cleanup.frequency_khz).toBeNull();
  });

  it('Cleanup Q-Pulse Width is the shared Select with "Same as layer"', async () => {
    const update = await show(galvoDepth);
    const depth = screen.getByTestId(`depth-map-settings-${ENTRY}`);
    expect(options(depth, 'Cleanup Q-Pulse Width (ns)').map((o) => o.text)).toEqual(['Same as layer', '100', '180']);
    pick(depth, 'Cleanup Q-Pulse Width (ns)', '180');
    expect(lastPatch(update).raster_settings.depth_cleanup.pulse_width_ns).toBe(180);
  });
});

describe('Galvo fields', () => {
  const card = () => document.body;

  it('BSL: Galvo source is the shared Select; a new source drops an incompatible width', async () => {
    const update = await show(withEntry(galvoBsl, (e) => { e.galvo = { source_id: 'fiber', pulse_width_ns: 100 }; }));
    expect(options(card(), 'Galvo source').map((o) => o.text)).toEqual(['MOPA fiber', 'Blue Diode']);
    pick(card(), 'Galvo source', 'diode');
    expect(update).toHaveBeenCalledWith(layer().id, ENTRY, { galvo: { source_id: 'diode', pulse_width_ns: null } });
  });

  it('BSL: Frequency commits on blur within the source range; reset clears it', async () => {
    let update = await show(galvoBsl);
    const field = screen.getByRole('spinbutton', { name: 'Frequency (kHz)' });
    fireEvent.change(field, { target: { value: '45' } });
    expect(update).not.toHaveBeenCalled();
    fireEvent.blur(field);
    expect(update).toHaveBeenCalledWith(layer().id, ENTRY, { galvo: { frequency_khz: 45 } });
    resetDesignStores();
    update = await show(withEntry(galvoBsl, (e) => { e.galvo = { source_id: 'fiber', frequency_khz: 45 }; }));
    fireEvent.click(screen.getByRole('button', { name: 'Use the profile frequency' }));
    expect(update).toHaveBeenCalledWith(layer().id, ENTRY, { galvo: { source_id: 'fiber', frequency_khz: null } });
  });

  it('BSL: Pulse width is the shared Select', async () => {
    const update = await show(galvoBsl);
    expect(options(card(), 'Q-Pulse Width (ns)').map((o) => o.text)).toEqual(['100', '180']);
    pick(card(), 'Q-Pulse Width (ns)', '180');
    expect(update).toHaveBeenCalledWith(layer().id, ENTRY, { galvo: { pulse_width_ns: 180 } });
  });

  it('JCZ: the nullable Frequency clamps to the source, rejects 0 and clears with an empty box', async () => {
    const update = await show(withEntry(galvoJcz, (e) => { e.galvo = { frequency_khz: 40 }; }));
    const field = screen.getByRole('spinbutton', { name: 'Frequency (kHz)' });
    expect(field).toHaveValue(40);
    expect(field).toHaveAttribute('placeholder', '30');
    fireEvent.change(field, { target: { value: '50' } });
    expect(update).not.toHaveBeenCalled();
    fireEvent.keyDown(field, { key: 'Enter' });
    expect(update).toHaveBeenLastCalledWith(layer().id, ENTRY, { galvo: { frequency_khz: 50 } });
    type(field, '0');
    expect(update).toHaveBeenCalledTimes(1);
    type(field, '500');
    expect(update).toHaveBeenLastCalledWith(layer().id, ENTRY, { galvo: { frequency_khz: 80 } });
    type(field, '');
    expect(update).toHaveBeenLastCalledWith(layer().id, ENTRY, { galvo: { frequency_khz: null } });
  });

  it('JCZ: Pulse width is the shared Select', async () => {
    const update = await show(galvoJcz);
    expect(options(card(), 'Q-Pulse Width (ns)').map((o) => o.text)).toEqual(['100', '200']);
    pick(card(), 'Q-Pulse Width (ns)', '200');
    expect(update).toHaveBeenCalledWith(layer().id, ENTRY, { galvo: { pulse_width_ns: 200 } });
  });
});

describe('Sub-layer Mode select', () => {
  it('re-picking the shown mode writes nothing, so a legacy cut entry is not turned into Line', async () => {
    const update = await show(withEntry(lineLayer, (entry) => { entry.operation = 'cut'; }));
    pick(screen.getByTestId('sub-layer-mode-control'), 'Mode', 'line');
    expect(update).not.toHaveBeenCalled();
    pick(screen.getByTestId('sub-layer-mode-control'), 'Mode', 'fill');
    expect(lastPatch(update).operation).toBe('fill');
  });
});

describe('Raster ramp length capability gating', () => {
  it('shows Ramp length on GRBL Image Threshold and commits on blur', async () => {
    const update = await show(withEntry(imageLayer, (entry) => {
      entry.raster_settings = makeRasterSettings({ mode: 'threshold', ramp_length_mm: 0, pass_through: false });
    }));
    const field = screen.getByRole('spinbutton', { name: 'Ramp length (mm)' });
    expect(field).toHaveValue(0);
    type(field, '1.5');
    expect(lastPatch(update).raster_settings?.ramp_length_mm).toBeCloseTo(1.5, 6);
  });

  it('shows Ramp length on Ruida Image Threshold', async () => {
    const ruidaProfile = makeMachineProfile({ id: 'ruida-1', firmware_type: 'ruida' });
    await show(() => {
      imageLayer();
      layer().entries[0].raster_settings = makeRasterSettings({ mode: 'threshold', ramp_length_mm: 0.8 });
      useMachineStore.setState({ profiles: [ruidaProfile], activeProfileId: ruidaProfile.id });
    });
    expect(screen.getByRole('spinbutton', { name: 'Ramp length (mm)' })).toHaveValue(0.8);
  });

  it('hides Ramp length for non-Threshold modes, Pass-Through, Fill, galvo, and Lihuiyu', async () => {
    // Floyd-Steinberg image
    await show(withEntry(imageLayer, (entry) => {
      entry.raster_settings = makeRasterSettings({ mode: 'floyd_steinberg', ramp_length_mm: 1.0 });
    }));
    expect(screen.queryByRole('spinbutton', { name: 'Ramp length (mm)' })).toBeNull();
    resetDesignStores();

    // Pass-Through Threshold image
    await show(withEntry(imageLayer, (entry) => {
      entry.raster_settings = makeRasterSettings({ mode: 'threshold', pass_through: true, ramp_length_mm: 1.0 });
    }));
    expect(screen.queryByRole('spinbutton', { name: 'Ramp length (mm)' })).toBeNull();
    resetDesignStores();

    // Vector Fill
    await show(fillLayer);
    expect(screen.queryByRole('spinbutton', { name: 'Ramp length (mm)' })).toBeNull();
    resetDesignStores();

    // BSL galvo Image Threshold
    await show(() => {
      imageLayer();
      layer().entries[0].raster_settings = makeRasterSettings({ mode: 'threshold', ramp_length_mm: 1.0 });
      const galvo = bslProfile();
      useMachineStore.setState({ profiles: [galvo], activeProfileId: galvo.id });
    });
    expect(screen.queryByRole('spinbutton', { name: 'Ramp length (mm)' })).toBeNull();
    resetDesignStores();

    // Lihuiyu K40 Image Threshold
    await show(() => {
      imageLayer();
      layer().entries[0].raster_settings = makeRasterSettings({ mode: 'threshold', ramp_length_mm: 1.0 });
      const lihuiyu = makeMachineProfile({ id: 'k40', firmware_type: 'lihuiyu' });
      useMachineStore.setState({ profiles: [lihuiyu], activeProfileId: lihuiyu.id });
    });
    expect(screen.queryByRole('spinbutton', { name: 'Ramp length (mm)' })).toBeNull();
  });
});

describe('Phase 3 Cut Tools in SubLayerStack', () => {
  it('Fill Grouping radio group updates raster_settings.fill_grouping_mode on standard Fill', async () => {
    const update = await show(fillLayer);
    const groupBlock = screen.getByTestId(`fill-grouping-${ENTRY}`);
    expect(within(groupBlock).getByRole('radiogroup', { name: 'Grouping' })).toBeInTheDocument();
    expect(within(groupBlock).getByLabelText('Fill all shapes at once')).toBeChecked();

    fireEvent.click(within(groupBlock).getByLabelText('Fill groups together'));
    expect(lastPatch(update).raster_settings.fill_grouping_mode).toBe('groups_together');

    fireEvent.click(within(groupBlock).getByLabelText('Fill shapes individually'));
    expect(lastPatch(update).raster_settings.fill_grouping_mode).toBe('shapes_individually');
  });

  it('Inline Pass-Through toggle binds raster_settings.pass_through and disables Mode, Line Interval, and DPI', async () => {
    let update = await show(imageLayer);
    const toggle = within(raster()).getByRole('checkbox', { name: 'Pass-Through' });
    expect(toggle).not.toBeChecked();
    expect(within(raster()).getByRole('combobox', { name: 'Mode' })).not.toBeDisabled();
    expect(within(raster()).getByRole('spinbutton', { name: 'Line Interval (mm)' })).not.toBeDisabled();
    expect(within(raster()).getByRole('spinbutton', { name: 'DPI' })).not.toBeDisabled();

    fireEvent.click(toggle);
    expect(lastPatch(update).raster_settings.pass_through).toBe(true);

    resetDesignStores();
    update = await show(withEntry(imageLayer, (entry) => {
      entry.raster_settings = makeRasterSettings({ mode: 'threshold', pass_through: true, ramp_length_mm: 1.0 });
    }));
    expect(within(raster()).getByRole('checkbox', { name: 'Pass-Through' })).toBeChecked();
    expect(within(raster()).getByTestId(`pass-through-notice-${ENTRY}`)).toBeInTheDocument();
    expect(within(raster()).getByRole('combobox', { name: 'Mode' })).toBeDisabled();
    expect(within(raster()).getByRole('spinbutton', { name: 'Line Interval (mm)' })).toBeDisabled();
    expect(within(raster()).getByRole('spinbutton', { name: 'DPI' })).toBeDisabled();
    expect(within(raster()).queryByRole('spinbutton', { name: 'Ramp length (mm)' })).toBeNull();
  });

  it('Wobble controls are offered on Galvo Fill and Galvo 3D Sliced sub-layers', async () => {
    // Galvo Fill
    const updateFill = await show(() => {
      fillLayer();
      useMachineStore.setState({ profiles: [bslProfile()], activeProfileId: 'bsl' });
    });
    const fillWobble = screen.getByRole('checkbox', { name: 'Wobble' });
    expect(fillWobble).not.toBeChecked();
    fireEvent.click(fillWobble);
    expect(lastPatch(updateFill).galvo.wobble.enabled).toBe(true);

    resetDesignStores();

    // Galvo 3D Sliced
    const updateDepth = await show(() => {
      depthMapLayer();
      useMachineStore.setState({ profiles: [bslProfile()], activeProfileId: 'bsl' });
    });
    const depthWobble = screen.getByRole('checkbox', { name: 'Wobble' });
    expect(depthWobble).not.toBeChecked();
    fireEvent.click(depthWobble);
    expect(lastPatch(updateDepth).galvo.wobble.enabled).toBe(true);

    resetDesignStores();

    // Regular Galvo Image (non-3D Sliced) still does not offer Wobble
    await show(() => {
      imageLayer();
      useMachineStore.setState({ profiles: [bslProfile()], activeProfileId: 'bsl' });
    });
    expect(screen.queryByRole('checkbox', { name: 'Wobble' })).toBeNull();
  });
});
