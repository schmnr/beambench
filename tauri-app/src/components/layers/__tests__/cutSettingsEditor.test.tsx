import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { CutSettingsEditor } from '../CutSettingsEditor';
import '@testing-library/jest-dom/vitest';
import { chooseOptionByValueSync, optionLabels, optionValues, selectedOptionLabel, selectedOptionValue } from '../../../test-utils/selectHelpers';
import { useProjectStore } from '../../../stores/projectStore';
import { useMachineStore } from '../../../stores/machineStore';
import { useAppStore } from '../../../stores/appStore';
import type { Layer } from '../../../types/project';
import {
  makeAppSettings,
  makeLayer as makeFixtureLayer,
  makeMachineProfile,
  makeProject,
  makeRasterSettings,
  makeVectorSettings,
} from '../../../test-utils/projectFixtures';

function makeLayer(overrides: Parameters<typeof makeFixtureLayer>[0] = {}): Layer {
  return makeFixtureLayer({
    id: 'layer-1',
    name: 'Test Layer',
    operation: 'line',
    color_tag: '#FF0000',
    speed_mm_min: 3000,
    power_percent: 80,
    ...overrides,
  });
}

const initialState = useProjectStore.getState();
const initialMachineState = useMachineStore.getState();
const initialAppState = useAppStore.getState();

afterEach(() => {
  cleanup();
  useProjectStore.setState(initialState, true);
  useMachineStore.setState(initialMachineState, true);
  useAppStore.setState(initialAppState, true);
  vi.restoreAllMocks();
});

describe('CutSettingsEditor', () => {
  it('displays fractional power and commits the complete value once', () => {
    const layer = makeLayer();
    const first = layer.entries[0];
    first.power_percent = 0.09;
    layer.entries.push({ ...first, id: 'second-entry' });
    const profile = makeMachineProfile({ firmware_type: 'bsl', galvo: {
      field_width_mm: 170, field_height_mm: 170, swap_xy: false, flip_x: false, flip_y: false,
      sources: [],
    } });
    const updateCutEntry = vi.fn();
    useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id });
    useProjectStore.setState({ project: makeProject({ layers: [layer] }), updateCutEntry });
    render(<CutSettingsEditor layerId={layer.id} onClose={vi.fn()} />);
    expect(screen.getByText(/\/0\.09%/)).toBeTruthy();
    const field = screen.getByRole('spinbutton', { name: 'Power (%)' }) as HTMLInputElement;
    const slider = screen.getByTestId(`sub-layer-power-slider-${first.id}`) as HTMLInputElement;
    expect(slider.value).toBe('0.09');
    fireEvent.change(field, { target: { value: '0.1' } });
    fireEvent.change(field, { target: { value: '0.12' } });
    expect(field.validity.stepMismatch).toBe(false);
    expect(updateCutEntry).not.toHaveBeenCalled();
    fireEvent.blur(field);
    expect(updateCutEntry).toHaveBeenCalledTimes(1);
    expect(updateCutEntry).toHaveBeenCalledWith(layer.id, first.id, { power_percent: 0.12 });
  });

  it('assigns a source offline and keeps the other galvo settings', () => {
    const layer = makeLayer();
    layer.entries[0].galvo = { frequency_khz: 35 };
    const updateCutEntry = vi.fn();
    useMachineStore.setState({ profiles: [], activeProfileId: null });
    useProjectStore.setState({ project: makeProject({ layers: [layer] }), updateCutEntry });
    render(<CutSettingsEditor layerId={layer.id} onClose={vi.fn()} />);
    chooseOptionByValueSync('Galvo source', 'diode');
    expect(updateCutEntry).toHaveBeenCalledWith(layer.id, layer.entries[0].id, {
      galvo: { frequency_khz: 35, source_id: 'diode' },
    });
  });

  it('edits the selected source parameters and drops incompatible overrides on a source change', () => {
    const layer = makeLayer();
    const profile = makeMachineProfile({ firmware_type: 'bsl', galvo: {
      field_width_mm: 170, field_height_mm: 170, swap_xy: false, flip_x: false, flip_y: false,
      sources: [
        { id: 'fiber', kind: 'fiber', name: 'MOPA fiber', default_frequency_khz: 30,
          frequency_khz_min: 1, frequency_khz_max: 4000, pulse_widths_ns: [100, 180],
          g3_pen_pulses: { pulse_width_us: 1, mopa_width_ns: 10 } },
        { id: 'diode', kind: 'diode', name: 'Blue diode', default_frequency_khz: 30,
          frequency_khz_min: 30, frequency_khz_max: 200, pulse_widths_ns: [] },
      ],
    } });
    layer.entries[0].galvo = { frequency_khz: 600, pulse_width_ns: 100, timing: { polygon_delay_us: 80 } };
    const updateCutEntry = vi.fn();
    useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id });
    useProjectStore.setState({ project: makeProject({ layers: [layer] }), updateCutEntry });
    render(<CutSettingsEditor layerId={layer.id} onClose={vi.fn()} />);
    // The sub-layer's own timing shows in the folded Timing heading.
    expect(screen.getByRole('button', { name: 'Timing (changed)' })).toBeInTheDocument();
    const change = (patch: object) => expect(updateCutEntry).toHaveBeenLastCalledWith(layer.id,
      layer.entries[0].id, { galvo: { ...layer.entries[0].galvo, ...patch } });
    const freq = screen.getByRole('spinbutton', { name: 'Frequency (kHz)' });
    expect(freq.getAttribute('max')).toBe('1000');
    fireEvent.change(freq, { target: { value: '45.5' } });
    fireEvent.blur(freq);
    change({ frequency_khz: 45.5 });
    fireEvent.click(screen.getByRole('button', { name: 'Use the profile frequency' }));
    change({ frequency_khz: null });
    chooseOptionByValueSync('Q-Pulse Width (ns)', '180');
    change({ pulse_width_ns: 180 });
    chooseOptionByValueSync('Galvo source', 'diode');
    change({ source_id: 'diode', pulse_width_ns: null, frequency_khz: null });
    const next = { ...layer, entries: [{ ...layer.entries[0], galvo: { source_id: 'diode' } }] };
    act(() => useProjectStore.setState({ project: makeProject({ layers: [next] }) }));
    expect(screen.queryByRole('combobox', { name: 'Q-Pulse Width (ns)' })).toBeNull();
    expect((screen.getByRole('spinbutton', { name: 'Frequency (kHz)' }) as HTMLInputElement).value).toBe('30');
  });

  it('hides the galvo source selector when neither the machine nor the project uses galvo sources', () => {
    const layer = makeLayer();
    const profile = makeMachineProfile();
    useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id });
    useProjectStore.setState({ project: makeProject({ layers: [layer] }) });
    render(<CutSettingsEditor layerId={layer.id} onClose={vi.fn()} />);
    expect(screen.queryByRole('combobox', { name: 'Galvo source' })).toBeNull();
  });

  it('shows the galvo source selector when the active machine is a galvo', () => {
    const layer = makeLayer();
    const profile = makeMachineProfile({
      galvo: {
        field_width_mm: 100, field_height_mm: 100, swap_xy: false, flip_x: false, flip_y: false,
        sources: [{ id: 'fiber', kind: 'fiber' }],
      },
    });
    useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id });
    useProjectStore.setState({ project: makeProject({ layers: [layer] }) });
    render(<CutSettingsEditor layerId={layer.id} onClose={vi.fn()} />);
    expect(screen.getByRole('combobox', { name: 'Galvo source' })).toBeDefined();
  });

  it('shows the galvo source selector on a plain entry when another layer already has a source', () => {
    const layer = makeLayer();
    const other = makeLayer({ id: 'layer-2', name: 'Other' });
    other.entries[0] = { ...other.entries[0], id: 'other-entry', galvo: { source_id: 'diode' } };
    useMachineStore.setState({ profiles: [], activeProfileId: null });
    useProjectStore.setState({ project: makeProject({ layers: [layer, other] }) });
    render(<CutSettingsEditor layerId={layer.id} onClose={vi.fn()} />);
    expect(screen.getByRole('combobox', { name: 'Galvo source' })).toBeDefined();
  });

  it('shows the source and pulse width a layer uses instead of a profile default entry', () => {
    const layer = makeLayer();
    const profile = makeMachineProfile({ firmware_type: 'bsl', galvo: {
      field_width_mm: 170, field_height_mm: 170, swap_xy: false, flip_x: false, flip_y: false,
      sources: [
        { id: 'fiber', kind: 'fiber', name: 'MOPA fiber', default_frequency_khz: 30,
          frequency_khz_min: 1, frequency_khz_max: 4000, pulse_widths_ns: [100, 180] },
        { id: 'diode', kind: 'diode', name: 'Blue diode', default_frequency_khz: 30,
          frequency_khz_min: 30, frequency_khz_max: 200, pulse_widths_ns: [] },
      ],
    } });
    useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id });
    useProjectStore.setState({ project: makeProject({ layers: [layer] }) });
    render(<CutSettingsEditor layerId={layer.id} onClose={vi.fn()} />);
    const shown = (name: string) => [selectedOptionLabel(name), optionLabels(name)];
    expect(shown('Galvo source')).toEqual(['MOPA fiber', ['MOPA fiber', 'Blue Diode']]);
    expect(shown('Q-Pulse Width (ns)')).toEqual(['100', ['100', '180']]);
  });

  function galvoProfile(pulseWidths: number[]) {
    return makeMachineProfile({
      galvo: {
        field_width_mm: 100, field_height_mm: 100, swap_xy: false, flip_x: false, flip_y: false,
        sources: [{
          id: 'source-1', kind: 'fiber', name: 'Fiber', max_power_percent: 100,
          frequency_khz_min: 20, frequency_khz_max: 100, default_frequency_khz: 30,
          pulse_widths_ns: pulseWidths,
        }],
      },
    });
  }

  it('sets and clears a cut entry frequency within the source range', () => {
    const layer = makeLayer();
    layer.entries[0].galvo = { source_id: 'source-1' };
    const updateCutEntry = vi.fn();
    const profile = galvoProfile([]);
    useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id });
    useProjectStore.setState({ project: makeProject({ layers: [layer] }), updateCutEntry });
    render(<CutSettingsEditor layerId={layer.id} onClose={vi.fn()} />);

    const field = screen.getByRole('spinbutton', { name: 'Frequency (kHz)' }) as HTMLInputElement;
    // An unset frequency shows the source default as a hint, not as a value.
    expect(field.value).toBe('');
    expect(field.placeholder).toBe('30');
    expect([field.min, field.max]).toEqual(['20', '100']);

    fireEvent.change(field, { target: { value: '45' } });
    expect(updateCutEntry).not.toHaveBeenCalled();
    fireEvent.blur(field);
    expect(updateCutEntry).toHaveBeenLastCalledWith(layer.id, layer.entries[0].id, {
      galvo: { source_id: 'source-1', frequency_khz: 45 },
    });

    // A value outside the source range is brought back inside it.
    fireEvent.change(field, { target: { value: '500' } });
    fireEvent.blur(field);
    expect(updateCutEntry).toHaveBeenLastCalledWith(layer.id, layer.entries[0].id, {
      galvo: { source_id: 'source-1', frequency_khz: 100 },
    });

    // No pulse width control for a source that does not offer one.
    expect(screen.queryByRole('combobox', { name: 'Q-Pulse Width (ns)' })).toBeNull();
  });

  it('clears a saved cut entry frequency back to the source default', () => {
    const layer = makeLayer();
    layer.entries[0].galvo = { source_id: 'source-1', frequency_khz: 45 };
    const updateCutEntry = vi.fn();
    const profile = galvoProfile([]);
    useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id });
    useProjectStore.setState({ project: makeProject({ layers: [layer] }), updateCutEntry });
    render(<CutSettingsEditor layerId={layer.id} onClose={vi.fn()} />);

    const field = screen.getByRole('spinbutton', { name: 'Frequency (kHz)' }) as HTMLInputElement;
    expect(field.value).toBe('45');
    // Leaving the field unchanged saves nothing.
    fireEvent.blur(field);
    expect(updateCutEntry).not.toHaveBeenCalled();
    fireEvent.change(field, { target: { value: '' } });
    fireEvent.keyDown(field, { key: 'Enter' });
    expect(updateCutEntry).toHaveBeenLastCalledWith(layer.id, layer.entries[0].id, {
      galvo: { source_id: 'source-1', frequency_khz: null },
    });
  });

  it('offers the pulse widths of a source that has them', () => {
    const layer = makeLayer();
    const updateCutEntry = vi.fn();
    const profile = galvoProfile([4, 100, 200]);
    useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id });
    useProjectStore.setState({ project: makeProject({ layers: [layer] }), updateCutEntry });
    render(<CutSettingsEditor layerId={layer.id} onClose={vi.fn()} />);

    expect(optionValues('Q-Pulse Width (ns)')).toEqual(['4', '100', '200']);
    chooseOptionByValueSync('Q-Pulse Width (ns)', '100');
    expect(updateCutEntry).toHaveBeenLastCalledWith(layer.id, layer.entries[0].id, {
      galvo: { pulse_width_ns: 100 },
    });
    // The shown width (the source's first) is already chosen: picking it again writes nothing, as a native select did.
    updateCutEntry.mockClear();
    chooseOptionByValueSync('Q-Pulse Width (ns)', '4');
    expect(updateCutEntry).not.toHaveBeenCalled();
  });

  it('keeps a saved pulse width visible when the source no longer lists it', () => {
    const layer = makeLayer();
    layer.entries[0].galvo = { pulse_width_ns: 55 };
    const profile = galvoProfile([]);
    useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id });
    useProjectStore.setState({ project: makeProject({ layers: [layer] }) });
    render(<CutSettingsEditor layerId={layer.id} onClose={vi.fn()} />);
    expect(selectedOptionValue('Q-Pulse Width (ns)')).toBe('55');
  });

  it('shows no galvo frequency or pulse width for a machine without galvo settings', () => {
    const layer = makeLayer();
    const profile = makeMachineProfile();
    useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id });
    useProjectStore.setState({ project: makeProject({ layers: [layer] }) });
    render(<CutSettingsEditor layerId={layer.id} onClose={vi.fn()} />);
    expect(screen.queryByRole('spinbutton', { name: 'Frequency (kHz)' })).toBeNull();
    expect(screen.queryByRole('combobox', { name: 'Q-Pulse Width (ns)' })).toBeNull();
  });

  it.each([
    ['mm', 'minutes', 6000],
    ['mm', 'seconds', 100],
    ['inches', 'minutes', 236.2],
    ['inches', 'seconds', 3.94],
  ] as const)('uses the profile maximum in %s per %s and reaches the exact machine speed', (display_unit, speed_time_unit, displayMax) => {
    const layer = makeLayer();
    const updateCutEntry = vi.fn().mockReturnValue(true);
    const profile = makeMachineProfile({ max_speed_mm_min: 6000 });
    useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id });
    useAppStore.setState({ settings: makeAppSettings({ display_unit, speed_time_unit }) });
    useProjectStore.setState({ project: makeProject({ layers: [layer] }), updateCutEntry });

    render(<CutSettingsEditor layerId={layer.id} onClose={vi.fn()} />);
    const slider = screen.getByTestId(`sub-layer-speed-slider-${layer.entries[0].id}`) as HTMLInputElement;
    const field = screen.getByRole('spinbutton', { name: /^Speed / }) as HTMLInputElement;
    expect(Number(slider.max)).toBe(displayMax);
    expect(Number(field.max)).toBe(displayMax);

    fireEvent.change(slider, { target: { value: slider.max } });
    fireEvent.pointerUp(slider);
    expect(slider.validity.stepMismatch).toBe(false);
    expect(updateCutEntry).toHaveBeenLastCalledWith(layer.id, layer.entries[0].id, { speed_mm_min: 6000 });

    fireEvent.change(field, { target: { value: String(displayMax * 2) } });
    expect(updateCutEntry).toHaveBeenLastCalledWith(layer.id, layer.entries[0].id, { speed_mm_min: 6000 });
  });

  it('updates speed limits when saving or switching profiles without rewriting project speeds', () => {
    const layer = makeLayer({ speed_mm_min: 12000 });
    const updateCutEntry = vi.fn();
    const first = makeMachineProfile({ id: 'first', max_speed_mm_min: 6000 });
    const second = makeMachineProfile({ id: 'second', max_speed_mm_min: 600000 });
    useMachineStore.setState({ profiles: [first, second], activeProfileId: first.id });
    useProjectStore.setState({ project: makeProject({ layers: [layer] }), updateCutEntry });
    render(<CutSettingsEditor layerId={layer.id} onClose={vi.fn()} />);
    const slider = screen.getByTestId(`sub-layer-speed-slider-${layer.entries[0].id}`) as HTMLInputElement;
    const field = screen.getByRole('spinbutton', { name: 'Speed (mm/min)' }) as HTMLInputElement;
    expect(slider.max).toBe('6000');
    expect(field.value).toBe('12000');
    expect(screen.getByRole('status').textContent).toBe('Requested speed exceeds the machine limit: 6000 mm/min');

    act(() => useMachineStore.setState({ profiles: [{ ...first, max_speed_mm_min: 7305 }, second] }));
    expect(slider.max).toBe('7305');
    expect(screen.getByRole('status').textContent).toContain('7305 mm/min');
    act(() => useMachineStore.setState({ activeProfileId: second.id }));
    expect(slider.max).toBe('600000');
    expect(field.max).toBe('600000');
    expect(field.value).toBe('12000');
    expect(screen.queryByRole('status')).toBeNull();
    expect(updateCutEntry).not.toHaveBeenCalled();
    expect(useProjectStore.getState().project?.layers[0].entries[0].speed_mm_min).toBe(12000);
  });

  it.each([
    ['speed', { speed_mm_min: 2500 }, ['1500', '2000', '2500']],
    ['power', { power_percent: 40 }, ['20', '30', '40']],
    ['passes', expect.objectContaining({ vector_settings: expect.objectContaining({ passes: 4 }) }), ['2', '3', '4']],
  ])('saves one %s change per slider drag', (name, patch, steps) => {
    const layer = makeLayer({ operation: 'cut' });
    const updateCutEntry = vi.fn().mockReturnValue(true);
    useMachineStore.setState({ profiles: [makeMachineProfile({ max_speed_mm_min: 6000 })], activeProfileId: null });
    useProjectStore.setState({ project: makeProject({ layers: [layer] }), updateCutEntry });
    render(<CutSettingsEditor layerId={layer.id} onClose={vi.fn()} />);
    const slider = screen.getByTestId(`sub-layer-${name}-slider-${layer.entries[0].id}`) as HTMLInputElement;

    for (const value of steps) fireEvent.change(slider, { target: { value } });
    expect(slider.value).toBe(steps[2]);
    expect(updateCutEntry).not.toHaveBeenCalled();
    fireEvent.pointerUp(slider);
    fireEvent.blur(slider);

    expect(updateCutEntry).toHaveBeenCalledTimes(1);
    expect(updateCutEntry).toHaveBeenCalledWith(layer.id, layer.entries[0].id, patch);
  });

  it('reaches a profile maximum that does not align with the numeric step', () => {
    const layer = makeLayer();
    const profile = makeMachineProfile({ max_speed_mm_min: 7305 });
    const updateCutEntry = vi.fn();
    useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id });
    useProjectStore.setState({ project: makeProject({ layers: [layer] }), updateCutEntry });
    render(<CutSettingsEditor layerId={layer.id} onClose={vi.fn()} />);
    const slider = screen.getByTestId(`sub-layer-speed-slider-${layer.entries[0].id}`) as HTMLInputElement;
    fireEvent.change(slider, { target: { value: slider.max } });
    fireEvent.pointerUp(slider);
    expect(slider.validity.stepMismatch).toBe(false);
    expect(updateCutEntry).toHaveBeenLastCalledWith(layer.id, layer.entries[0].id, { speed_mm_min: 7305 });
  });

  it.each([undefined, 0, -1, NaN, Infinity])('keeps a usable fallback when the profile maximum is %s', (maxSpeed) => {
    const layer = makeLayer({ speed_mm_min: 600000 });
    const profile = makeMachineProfile({ max_speed_mm_min: maxSpeed });
    useMachineStore.setState({ profiles: maxSpeed === undefined ? [] : [profile], activeProfileId: profile.id });
    useProjectStore.setState({ project: makeProject({ layers: [layer] }) });
    render(<CutSettingsEditor layerId={layer.id} onClose={vi.fn()} />);
    const slider = screen.getByTestId(`sub-layer-speed-slider-${layer.entries[0].id}`) as HTMLInputElement;
    expect(slider.max).toBe('50000');
    expect(screen.queryByRole('status')).toBeNull();
  });

  it('renders the shared stacked sub-layer editor inside the dialog', () => {
    const layer = makeLayer();
    useProjectStore.setState({
      project: makeProject({ layers: [layer], objects: [], assets: [] }),
    });

    render(<CutSettingsEditor layerId="layer-1" onClose={vi.fn()} />);

    expect(screen.getByTestId('cut-settings-overlay')).toBeDefined();
    expect(screen.getByTestId('layer-name-input')).toBeDefined();
    expect(screen.getByTestId('sub-layer-card-0')).toBeDefined();
    expect(screen.getByTestId('add-sub-layer')).toBeDefined();
  });

  it('renaming the layer routes through projectStore.updateLayer', () => {
    const layer = makeLayer();
    const updateLayer = vi.fn().mockResolvedValue(true);
    useProjectStore.setState({
      project: makeProject({ layers: [layer], objects: [], assets: [] }),
      updateLayer,
    });

    render(<CutSettingsEditor layerId="layer-1" onClose={vi.fn()} />);
    fireEvent.change(screen.getByTestId('layer-name-input'), {
      target: { value: 'Renamed Layer' },
    });

    expect(updateLayer).toHaveBeenCalledWith('layer-1', { name: 'Renamed Layer' });
  });

  it('adding a sub-layer calls projectStore.addCutEntry after the last entry', () => {
    const layer = makeLayer({
      entries: [
        {
          ...makeLayer().entries[0],
          id: 'entry-a',
        },
      ],
    });
    const addCutEntry = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({
      project: makeProject({ layers: [layer], objects: [], assets: [] }),
      addCutEntry,
    });

    render(<CutSettingsEditor layerId="layer-1" onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('add-sub-layer'));

    expect(addCutEntry).toHaveBeenCalledWith('layer-1', 'entry-a');
  });

  it('changing a sub-layer mode patches the targeted cut entry', () => {
    const layer = makeLayer();
    const updateCutEntry = vi.fn().mockReturnValue(true);
    useProjectStore.setState({
      project: makeProject({ layers: [layer], objects: [], assets: [] }),
      updateCutEntry,
    });

    render(<CutSettingsEditor layerId="layer-1" onClose={vi.fn()} />);
    chooseOptionByValueSync('Mode', 'fill');

    expect(updateCutEntry).toHaveBeenCalledWith(
      'layer-1',
      layer.entries[0].id,
      expect.objectContaining({
        operation: 'fill',
        vector_settings: null,
      }),
    );
    expect(updateCutEntry.mock.calls[0][2].raster_settings).not.toBeNull();
  });

  it('converts speed fields through the selected speed time unit', () => {
    const layer = makeLayer({ speed_mm_min: 3000 });
    const updateCutEntry = vi.fn().mockReturnValue(true);
    useProjectStore.setState({
      project: makeProject({ layers: [layer], objects: [], assets: [] }),
      updateCutEntry,
    });
    useAppStore.setState({
      settings: makeAppSettings({ speed_time_unit: 'seconds' }),
    });

    render(<CutSettingsEditor layerId="layer-1" onClose={vi.fn()} />);

    expect(screen.getByText('Speed (mm/sec)')).toBeDefined();
    const speedInput = screen.getByRole('spinbutton', { name: 'Speed (mm/sec)' });
    fireEvent.change(speedInput, { target: { value: '75' } });

    expect(updateCutEntry).toHaveBeenCalledWith('layer-1', layer.entries[0].id, {
      speed_mm_min: 4500,
    });
  });

  it('provides sliders for speed and passes that update the targeted cut entry', () => {
    const layer = makeLayer({
      speed_mm_min: 3000,
      vector_settings: makeVectorSettings({ passes: 2 }),
    });
    const updateCutEntry = vi.fn().mockReturnValue(true);
    useProjectStore.setState({
      project: makeProject({ layers: [layer], objects: [], assets: [] }),
      updateCutEntry,
    });

    render(<CutSettingsEditor layerId="layer-1" onClose={vi.fn()} />);

    fireEvent.change(screen.getByTestId(`sub-layer-speed-slider-${layer.entries[0].id}`), {
      target: { value: '4500' },
    });
    fireEvent.pointerUp(screen.getByTestId(`sub-layer-speed-slider-${layer.entries[0].id}`));
    expect(updateCutEntry).toHaveBeenCalledWith('layer-1', layer.entries[0].id, {
      speed_mm_min: 4500,
    });

    const passesSlider = screen.getByTestId(`sub-layer-passes-slider-${layer.entries[0].id}`);
    expect(passesSlider.getAttribute('max')).toBe('50');
    fireEvent.change(passesSlider, {
      target: { value: '4' },
    });
    fireEvent.pointerUp(passesSlider);
    expect(updateCutEntry).toHaveBeenCalledWith(
      'layer-1',
      layer.entries[0].id,
      expect.objectContaining({
        vector_settings: expect.objectContaining({ passes: 4 }),
      }),
    );
  });

  it('vector-backed mode picker only offers line, fill, and offset fill', () => {
    const layer = makeLayer();
    useProjectStore.setState({
      project: makeProject({ layers: [layer], objects: [], assets: [] }),
    });

    render(<CutSettingsEditor layerId="layer-1" onClose={vi.fn()} />);

    expect(selectedOptionLabel('Mode')).toBe('Line');
    expect(optionValues('Mode')).toEqual(['line', 'fill', 'offset_fill']);
  });

  it('legacy cut entries render on the line surface and cannot switch back to cut or score', () => {
    const layer = makeLayer({
      operation: 'cut',
      vector_settings: makeVectorSettings(),
    });
    useProjectStore.setState({
      project: makeProject({ layers: [layer], objects: [], assets: [] }),
    });

    render(<CutSettingsEditor layerId="layer-1" onClose={vi.fn()} />);

    expect(selectedOptionLabel('Mode')).toBe('Line');
    expect(optionValues('Mode')).toEqual(['line', 'fill', 'offset_fill']);
    expect(screen.getByText('Perforation')).toBeDefined();
  });

  it('switching to offset fill keeps both raster and vector settings available', () => {
    const layer = makeLayer();
    const updateCutEntry = vi.fn().mockReturnValue(true);
    useProjectStore.setState({
      project: makeProject({ layers: [layer], objects: [], assets: [] }),
      updateCutEntry,
    });

    render(<CutSettingsEditor layerId="layer-1" onClose={vi.fn()} />);
    chooseOptionByValueSync('Mode', 'offset_fill');

    expect(updateCutEntry).toHaveBeenCalledWith(
      'layer-1',
      layer.entries[0].id,
      expect.objectContaining({
        operation: 'offset_fill',
      }),
    );
    expect(updateCutEntry.mock.calls[0][2].raster_settings).not.toBeNull();
    expect(updateCutEntry.mock.calls[0][2].vector_settings).not.toBeNull();
  });

  it('offset fill line interval changes update raster settings', () => {
    const layer = makeLayer({
      operation: 'offset_fill',
      raster_settings: makeRasterSettings({ line_interval_mm: 0.1, dpi: 254 }),
      vector_settings: makeVectorSettings(),
    });
    const updateCutEntry = vi.fn().mockReturnValue(true);
    useProjectStore.setState({
      project: makeProject({ layers: [layer], objects: [], assets: [] }),
      updateCutEntry,
    });

    render(<CutSettingsEditor layerId="layer-1" onClose={vi.fn()} />);
    const interval = screen.getByDisplayValue('0.1');
    fireEvent.change(interval, {
      target: { value: '0.08' },
    });
    fireEvent.blur(interval);

    expect(updateCutEntry).toHaveBeenCalledWith(
      'layer-1',
      layer.entries[0].id,
      expect.objectContaining({
        raster_settings: expect.objectContaining({
          line_interval_mm: 0.08,
          dpi: Math.round(25.4 / 0.08),
        }),
      }),
    );
  });

  it('offset fill hides perforation and gcode prefix/suffix fields', () => {
    const layer = makeLayer({
      operation: 'offset_fill',
      raster_settings: makeRasterSettings({ line_interval_mm: 0.1, dpi: 254 }),
      vector_settings: makeVectorSettings(),
    });
    useProjectStore.setState({
      project: makeProject({ layers: [layer], objects: [], assets: [] }),
    });

    render(<CutSettingsEditor layerId="layer-1" onClose={vi.fn()} />);

    expect(screen.queryByText('Perforation')).toBeNull();
    expect(screen.queryByText('G-code Prefix')).toBeNull();
    expect(screen.queryByText('G-code Suffix')).toBeNull();
  });

  it('hides min power and z offset for the default GRBL vector settings surface', () => {
    const layer = makeLayer();
    useProjectStore.setState({
      project: makeProject({ layers: [layer], objects: [], assets: [] }),
    });
    useMachineStore.setState({
      profiles: [makeMachineProfile({ id: 'profile-1', firmware_type: 'grbl', supports_z_moves: false })],
      activeProfileId: 'profile-1',
    });

    render(<CutSettingsEditor layerId="layer-1" onClose={vi.fn()} />);

    expect(screen.queryByText('Min Power (%)')).toBeNull();
    expect(screen.queryByText('Z Offset (mm)')).toBeNull();
  });

  it('saves a simulation offset with machine Z movement disabled', () => {
    const layer = makeLayer();
    const updateCutEntry = vi.fn().mockReturnValue(true);
    const profile = makeMachineProfile({
      firmware_type: 'bsl', supports_z_moves: false,
      galvo: {
        field_width_mm: 170, field_height_mm: 170, swap_xy: false, flip_x: false, flip_y: false,
        sources: [{ id: 'fiber', kind: 'fiber' }],
      },
    });
    useProjectStore.setState({ project: makeProject({ layers: [layer] }), updateCutEntry });
    useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id });
    render(<CutSettingsEditor layerId={layer.id} onClose={vi.fn()} />);
    const input = screen.getByRole('spinbutton', { name: 'Z offset for simulation (mm)' });
    fireEvent.change(input, { target: { value: '-1.25' } });
    fireEvent.blur(input);
    expect(updateCutEntry).toHaveBeenCalledWith(layer.id, layer.entries[0].id, { z_offset_mm: -1.25 });
  });

  it('shows min power and Z offset for a DSP profile with Z movement enabled', () => {
    const layer = makeLayer();
    useProjectStore.setState({
      project: makeProject({ layers: [layer], objects: [], assets: [] }),
    });
    useMachineStore.setState({
      profiles: [makeMachineProfile({ id: 'profile-1', firmware_type: 'ruida', supports_z_moves: true })],
      activeProfileId: 'profile-1',
    });

    render(<CutSettingsEditor layerId="layer-1" onClose={vi.fn()} />);

    expect(screen.getByText('Min Power (%)')).toBeDefined();
    expect(screen.getByText('Z Offset (mm)')).toBeDefined();
  });

  it('shows min power for grayscale image entries even on non-DSP profiles', () => {
    const layer = makeLayer({
      operation: 'image',
      raster_settings: makeRasterSettings({ mode: 'grayscale' }),
      vector_settings: null,
    });
    useProjectStore.setState({
      project: makeProject({ layers: [layer], objects: [], assets: [] }),
    });
    useMachineStore.setState({
      profiles: [makeMachineProfile({ id: 'profile-1', firmware_type: 'grbl', supports_z_moves: false })],
      activeProfileId: 'profile-1',
    });

    render(<CutSettingsEditor layerId="layer-1" onClose={vi.fn()} />);

    expect(screen.getByText('Min Power (%)')).toBeDefined();
    expect(screen.queryByText('Z Offset (mm)')).toBeNull();
  });

  it('layer switch arrows use onSwitchLayer and close button closes the dialog', () => {
    const first = makeLayer({ id: 'layer-1', name: 'First' });
    const second = makeLayer({ id: 'layer-2', name: 'Second' });
    const onClose = vi.fn();
    const onSwitchLayer = vi.fn();
    useProjectStore.setState({
      project: makeProject({ layers: [first, second], objects: [], assets: [] }),
    });

    render(
      <CutSettingsEditor
        layerId="layer-1"
        onClose={onClose}
        onSwitchLayer={onSwitchLayer}
      />,
    );

    expect(screen.getByRole('button', { name: 'Previous layer' })).toBeDisabled();
    fireEvent.click(screen.getByRole('button', { name: 'Next layer' }));
    expect(onSwitchLayer).toHaveBeenCalledWith('layer-2');

    fireEvent.click(screen.getByTestId('close-btn'));
    expect(onClose).toHaveBeenCalled();
  });

  it('is a modal dialog named Cut Settings on the shared frame', () => {
    useProjectStore.setState({ project: makeProject({ layers: [makeLayer()], objects: [], assets: [] }) });
    render(<CutSettingsEditor layerId="layer-1" onClose={vi.fn()} />);
    const dialog = screen.getByRole('dialog', { name: 'Cut settings' });
    expect(dialog).toHaveAttribute('aria-modal', 'true');
    expect(dialog).toHaveAttribute('data-testid', 'cut-settings-dialog');
    expect(within(dialog).getByRole('heading', { name: 'Cut settings' })).toBeInTheDocument();
    expect(screen.getByTestId('cut-settings-overlay')).toContainElement(dialog);
  });

  it('keeps the controls in order: Previous layer, Name, Next layer, then Close', () => {
    useProjectStore.setState({ project: makeProject({ layers: [makeLayer()], objects: [], assets: [] }) });
    render(<CutSettingsEditor layerId="layer-1" onClose={vi.fn()} />);
    const dialog = screen.getByRole('dialog', { name: 'Cut settings' });
    const order = [
      within(dialog).getByRole('button', { name: 'Previous layer' }),
      within(dialog).getByRole('textbox', { name: 'Name' }),
      within(dialog).getByRole('button', { name: 'Next layer' }),
      within(dialog).getByTestId('close-btn'),
    ];
    for (let i = 1; i < order.length; i += 1) {
      expect(order[i - 1].compareDocumentPosition(order[i]) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    }
    expect(within(dialog).getByTestId('close-btn')).toHaveTextContent('Close');
  });

  it('the Name field is labelled and writes on every keystroke, as before', () => {
    const updateLayer = vi.fn().mockResolvedValue(true);
    useProjectStore.setState({ project: makeProject({ layers: [makeLayer()], objects: [], assets: [] }), updateLayer });
    render(<CutSettingsEditor layerId="layer-1" onClose={vi.fn()} />);
    const name = screen.getByRole('textbox', { name: 'Name' });
    expect(name).toHaveAttribute('data-testid', 'layer-name-input');
    expect(name).toHaveValue('Test Layer');
    fireEvent.change(name, { target: { value: 'Te' } });
    expect(updateLayer).toHaveBeenLastCalledWith('layer-1', { name: 'Te' });
    fireEvent.change(name, { target: { value: 'Tes' } });
    expect(updateLayer).toHaveBeenCalledTimes(2);
  });

  it('opens with focus on Previous layer, or on Name when there is no previous layer', () => {
    const first = makeLayer({ id: 'layer-1', name: 'First' });
    const second = makeLayer({ id: 'layer-2', name: 'Second' });
    useProjectStore.setState({ project: makeProject({ layers: [first, second], objects: [], assets: [] }) });
    const view = render(<CutSettingsEditor layerId="layer-2" onClose={vi.fn()} />);
    expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Previous layer' }));
    view.unmount();
    render(<CutSettingsEditor layerId="layer-1" onClose={vi.fn()} />);
    expect(document.activeElement).toBe(screen.getByRole('textbox', { name: 'Name' }));
  });

  it('closes on Escape (from a field or the page) and on a backdrop click, not on a click inside', () => {
    useProjectStore.setState({ project: makeProject({ layers: [makeLayer()], objects: [], assets: [] }) });
    const onClose = vi.fn();
    render(<CutSettingsEditor layerId="layer-1" onClose={onClose} />);
    fireEvent.click(screen.getByRole('dialog', { name: 'Cut settings' }));
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.keyDown(screen.getByRole('textbox', { name: 'Name' }), { key: 'Escape' });
    expect(onClose).toHaveBeenCalledTimes(1);
    (document.activeElement as HTMLElement | null)?.blur();
    fireEvent.keyDown(document.body, { key: 'Escape' });
    expect(onClose).toHaveBeenCalledTimes(2);
    fireEvent.click(screen.getByTestId('cut-settings-overlay'));
    expect(onClose).toHaveBeenCalledTimes(3);
  });

  it('an open Select keeps Escape for itself and the dialog stays open', () => {
    useProjectStore.setState({ project: makeProject({ layers: [makeLayer()], objects: [], assets: [] }) });
    const onClose = vi.fn();
    render(<CutSettingsEditor layerId="layer-1" onClose={onClose} />);
    const mode = screen.getByRole('combobox', { name: 'Mode' });
    fireEvent.click(mode);
    fireEvent.keyDown(mode, { key: 'Escape' });
    expect(screen.queryByRole('listbox')).toBeNull();
    expect(onClose).not.toHaveBeenCalled();
  });

  it('discards a half-typed cut setting when another document opens with identical IDs and values', () => {
    const makeDocument = () => makeProject({ layers: [makeLayer()], objects: [], assets: [] });
    const updateCutEntry = vi.fn();
    useProjectStore.setState({ project: makeDocument(), updateCutEntry });
    render(<CutSettingsEditor layerId="layer-1" onClose={vi.fn()} />);
    const draftInput = () => screen.getByLabelText(/^Kerf Offset/) as HTMLInputElement;
    const initial = draftInput().value;
    fireEvent.change(draftInput(), { target: { value: '1.5' } });
    expect(draftInput().value).toBe('1.5');
    act(() => {
      useProjectStore.getState().setProject(makeDocument());
    });
    expect(draftInput().value).toBe(initial);
    fireEvent.blur(draftInput());
    expect(updateCutEntry).not.toHaveBeenCalled();
  });
});
