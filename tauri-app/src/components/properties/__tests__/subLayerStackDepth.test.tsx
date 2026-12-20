import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { SubLayerStack } from '../SubLayerStack';
import { useProjectStore } from '../../../stores/projectStore';
import { useMachineStore } from '../../../stores/machineStore';
import {
  makeLayer,
  makeMachineProfile,
  makeProject,
  makeRasterSettings,
} from '../../../test-utils/projectFixtures';
import type { RasterMode } from '../../../types/project';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null) }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));

const initialProject = useProjectStore.getState();
const initialMachine = useMachineStore.getState();

afterEach(() => {
  cleanup();
  useProjectStore.setState(initialProject, true);
  useMachineStore.setState(initialMachine, true);
});

function showImageLayer(mode: RasterMode, updateCutEntry = vi.fn(), interval = 0.1) {
  const layer = makeLayer({
    id: 'l1',
    name: 'Relief',
    operation: 'image',
    raster_settings: makeRasterSettings({ mode, line_interval_mm: interval }),
  });
  useProjectStore.setState({
    project: makeProject({ layers: [layer], objects: [], assets: [] }),
    selectedLayerId: 'l1',
    updateCutEntry,
  });
  render(<SubLayerStack layerId="l1" />);
  return updateCutEntry;
}

function useGalvoProfile() {
  const profile = makeMachineProfile({
    id: 'galvo-1',
    galvo: { field_width_mm: 110, field_height_mm: 110, sources: [{ id: 'fiber', kind: 'fiber' }] },
  } as Parameters<typeof makeMachineProfile>[0]);
  useMachineStore.setState({ profiles: [profile], activeProfileId: 'galvo-1' });
}

/** The raster Mode select (the shared Select inside the Raster block). */
const rasterModeSelect = () => within(screen.getByTestId('raster-settings-entry-1')).getByRole('combobox', { name: 'Mode' });

/** Open the raster Mode select, read its options, and close it again. */
function imageModeList(): Array<{ value: string | null; name: string; disabled: boolean }> {
  const trigger = rasterModeSelect();
  fireEvent.click(trigger);
  const found = within(screen.getByRole('listbox')).getAllByRole('option').map((option) => ({
    value: option.getAttribute('data-value'),
    name: option.textContent ?? '',
    disabled: option.getAttribute('aria-disabled') === 'true',
  }));
  fireEvent.keyDown(trigger, { key: 'Escape' });
  return found;
}

function imageModeOptions(): Array<string | null> {
  return imageModeList().map((option) => option.value);
}

describe('3D Sliced in the sub-layer stack', () => {
  it('offers 3D Sliced on a GRBL gantry with overscan and gantry cleanup settings', () => {
    const profile = makeMachineProfile();
    useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id });
    const select = showImageLayer('floyd_steinberg');
    fireEvent.click(rasterModeSelect());
    fireEvent.click(within(screen.getByRole('listbox')).getByRole('option', { name: '3D Sliced (Experimental)' }));
    expect(select).toHaveBeenCalledWith('l1', 'entry-1', {
      raster_settings: expect.objectContaining({ mode: 'depth_map', depth_layers: 4 }),
    });
    cleanup();

    const update = showImageLayer('depth_map');
    expect(screen.getByLabelText('Overscan (mm)')).toBeDefined();
    expect(screen.getByLabelText('Start at pass')).toBeDefined();
    expect(screen.queryByTestId('sub-layer-passes-slider-entry-1')).toBeNull();
    fireEvent.click(screen.getByLabelText('Enable cleanup pass'));
    expect(update).toHaveBeenCalledWith('l1', 'entry-1', {
      raster_settings: expect.objectContaining({
        depth_cleanup: expect.objectContaining({ speed_mm_min: 1000, line_interval_mm: 0.1 }),
      }),
    });
  });

  it('keeps galvo pulse settings when editing a cleanup pass on a gantry', () => {
    const profile = makeMachineProfile();
    useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id });
    const updateCutEntry = vi.fn();
    const depth_cleanup = {
      every_n_passes: 2, speed_mm_min: 1200, power_percent: 12, line_interval_mm: 0.1,
      whole_image: false, frequency_khz: 40, pulse_width_ns: 50,
    };
    const layer = makeLayer({
      id: 'l1', operation: 'image', raster_settings: makeRasterSettings({ mode: 'depth_map', depth_cleanup }),
    });
    useProjectStore.setState({
      project: makeProject({ layers: [layer] }), selectedLayerId: 'l1', updateCutEntry,
    });
    render(<SubLayerStack layerId="l1" />);
    expect(screen.queryByLabelText(/Cleanup frequency/)).toBeNull();
    expect(screen.queryByLabelText(/Cleanup Q-Pulse Width/)).toBeNull();
    const power = screen.getByLabelText('Cleanup power (%)');
    fireEvent.change(power, { target: { value: '10' } });
    fireEvent.blur(power);
    expect(updateCutEntry).toHaveBeenCalledWith('l1', 'entry-1', {
      raster_settings: expect.objectContaining({ depth_cleanup: { ...depth_cleanup, power_percent: 10 } }),
    });
  });

  it('keeps the mode off unsupported machines and available on galvos', () => {
    const profile = makeMachineProfile({ firmware_type: 'marlin' });
    useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id });
    showImageLayer('floyd_steinberg');
    expect(imageModeOptions()).not.toContain('depth_map');
    cleanup();

    useGalvoProfile();
    showImageLayer('floyd_steinberg');
    expect(imageModeList()).toContainEqual({ value: 'depth_map', name: '3D Sliced (Experimental)', disabled: false });
  });

  it('keeps the option visible when the entry already uses it', () => {
    showImageLayer('depth_map');
    expect(imageModeOptions()).toContain('depth_map');
  });

  it('offers grayscale on BSL and preserves a conflicting JCZ mode for repair', () => {
    useGalvoProfile();
    const update = showImageLayer('grayscale');
    expect(imageModeList()[0]).toEqual({ value: 'grayscale', name: 'Grayscale · Unsupported on this machine', disabled: true });
    expect(update).not.toHaveBeenCalled();
    cleanup();
    showImageLayer('floyd_steinberg');
    expect(imageModeOptions()).not.toContain('grayscale');
    cleanup();
    useMachineStore.setState({ runtimeControllerModel: 'bsl' });
    showImageLayer('floyd_steinberg');
    expect(imageModeOptions()).toContain('grayscale');
    expect(screen.queryByLabelText('Overscan (mm)')).toBeNull();
  });

  it('hides gantry overscan on galvos and ordinary passes in 3D Sliced mode', () => {
    showImageLayer('floyd_steinberg');
    expect(screen.getByLabelText('Overscan (mm)')).toBeDefined();
    cleanup();
    useGalvoProfile();
    showImageLayer('floyd_steinberg');
    expect(screen.getByTestId('sub-layer-passes-slider-entry-1')).toBeDefined();
    expect(screen.queryByLabelText('Overscan (mm)')).toBeNull();
    expect(screen.queryByLabelText('Number of Passes')).toBeNull();
    cleanup();

    showImageLayer('depth_map');
    expect(screen.queryByTestId('sub-layer-passes-slider-entry-1')).toBeNull();
    expect(screen.queryByLabelText('Overscan (mm)')).toBeNull();
    expect(screen.getByLabelText('Number of Passes')).toBeDefined();
    expect(screen.getByLabelText('Scan Angle (°)')).toBeDefined();
    expect(screen.getByLabelText('Line Interval (mm)')).toBeDefined();
    expect(screen.getByText(/Darker areas are engraved more times/)).toBeDefined();
  });

  it('keeps the third decimal of the stored interval visible', () => {
    useGalvoProfile();
    showImageLayer('depth_map', vi.fn(), 0.015);
    expect((screen.getByLabelText('Line Interval (mm)') as HTMLInputElement).value).toBe('0.015');
  });

  it('saves a depth setting on the cut entry with the rest of its image settings', () => {
    useGalvoProfile();
    const updateCutEntry = showImageLayer('depth_map');
    const passes = screen.getByLabelText('Number of Passes');
    fireEvent.change(passes, { target: { value: '300' } });
    fireEvent.blur(passes);
    expect(updateCutEntry).toHaveBeenCalledWith('l1', 'entry-1', {
      raster_settings: expect.objectContaining({ mode: 'depth_map', depth_layers: 300, line_interval_mm: 0.1 }),
    });
  });
  it('leaves 3D Sliced behind when the entry is switched to another operation', () => {
    useGalvoProfile();
    const updateCutEntry = showImageLayer('depth_map');
    fireEvent.click(within(screen.getByTestId('sub-layer-mode-control')).getByRole('combobox', { name: 'Mode' }));
    fireEvent.click(within(screen.getByRole('listbox')).getByRole('option', { name: 'Fill' }));

    expect(updateCutEntry).toHaveBeenCalledTimes(1);
    const patch = updateCutEntry.mock.calls[0][2];
    expect(patch.operation).toBe('fill');
    // Fill has no mode selector, so a kept 3D Sliced mode could not be seen or changed.
    expect(patch.raster_settings.mode).toBe('floyd_steinberg');
  });
});
