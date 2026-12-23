/**
 * The sub-layer core cut fields (Speed, Power, Passes, Min Power, Z offset)
 * drive the laser, so each commits exactly what it did before the stage 3
 * restyle: the same value in mm and in inches, the same clamps, the same
 * commit moment (on change, or on blur / Enter with Escape to revert), and an
 * empty field is rejected without writing anything.
 */
import '@testing-library/jest-dom/vitest';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, screen } from '@testing-library/react';
import { SubLayerStack } from '../SubLayerStack';
import { useAppStore } from '../../../stores/appStore';
import { useMachineStore } from '../../../stores/machineStore';
import { useProjectStore } from '../../../stores/projectStore';
import { makeAppSettings, makeMachineProfile, makeProject } from '../../../test-utils/projectFixtures';
import type { MachineProfile } from '../../../types/machine';
import {
  bslProfile,
  fillLayer,
  galvoBsl,
  lineLayer,
  lineLayerData,
  LINE_LAYER_ID,
  rect,
  renderSurface,
  resetDesignStores,
  type Fixture,
} from '../../layout/__tests__/designModeParity/fixtures';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null), convertFileSrc: (p: string) => p }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));

afterEach(() => resetDesignStores());

const ENTRY = 'entry-1';

/** A line layer on `profile` (none: no machine). */
function onProfile(profile: MachineProfile | null): Fixture {
  return () => {
    useMachineStore.setState(profile ? { profiles: [profile], activeProfileId: profile.id } : { profiles: [], activeProfileId: null });
    useProjectStore.setState({ project: makeProject({ layers: [lineLayerData()], objects: [rect()] }), selectedLayerId: LINE_LAYER_ID });
  };
}

async function show(fixture: Fixture, settings: Parameters<typeof makeAppSettings>[0] = {}) {
  useAppStore.setState({ settings: makeAppSettings(settings) });
  fixture();
  const updateCutEntry = vi.fn().mockReturnValue(true);
  useProjectStore.setState({ updateCutEntry });
  const layerId = useProjectStore.getState().project!.layers[0].id;
  await renderSurface(() => {}, <SubLayerStack layerId={layerId} />);
  return updateCutEntry;
}

const INCHES = { display_unit: 'inches' } as const;
const zProfile = () => makeMachineProfile({ id: 'z', supports_z_moves: true } as Partial<MachineProfile>);

describe('Speed', () => {
  it('mm/min: the number box commits on change', async () => {
    const update = await show(lineLayer);
    fireEvent.change(screen.getByRole('spinbutton', { name: 'Speed (mm/min)' }), { target: { value: '4500' } });
    expect(update).toHaveBeenCalledWith(LINE_LAYER_ID, ENTRY, { speed_mm_min: 4500 });
  });

  it('in/min: the same speed in inches converts to mm/min', async () => {
    const update = await show(lineLayer, INCHES);
    fireEvent.change(screen.getByRole('spinbutton', { name: 'Speed (in/min)' }), { target: { value: '100' } });
    expect(update).toHaveBeenCalledWith(LINE_LAYER_ID, ENTRY, { speed_mm_min: 2540 });
  });

  it('mm/sec: the slider converts seconds to mm/min', async () => {
    const update = await show(lineLayer, { speed_time_unit: 'seconds' });
    fireEvent.change(screen.getByRole('slider', { name: 'Speed (mm/sec)' }), { target: { value: '60' } });
    fireEvent.pointerUp(screen.getByRole('slider', { name: 'Speed (mm/sec)' }));
    expect(update).toHaveBeenCalledWith(LINE_LAYER_ID, ENTRY, { speed_mm_min: 3600 });
  });

  it('a speed over the machine maximum is clamped to it, in mm and in inches', async () => {
    let update = await show(lineLayer);
    fireEvent.change(screen.getByRole('spinbutton', { name: 'Speed (mm/min)' }), { target: { value: '9000' } });
    expect(update).toHaveBeenCalledWith(LINE_LAYER_ID, ENTRY, { speed_mm_min: 6000 });
    resetDesignStores();
    update = await show(lineLayer, INCHES);
    fireEvent.change(screen.getByRole('spinbutton', { name: 'Speed (in/min)' }), { target: { value: '1000' } });
    expect(update).toHaveBeenCalledWith(LINE_LAYER_ID, ENTRY, { speed_mm_min: 6000 });
  });

  it('without a machine the ceiling is 50000 mm/min', async () => {
    const update = await show(onProfile(null));
    fireEvent.change(screen.getByRole('spinbutton', { name: 'Speed (mm/min)' }), { target: { value: '999999' } });
    expect(update).toHaveBeenCalledWith(LINE_LAYER_ID, ENTRY, { speed_mm_min: 50000 });
  });

  it('the slider at its rounded in/sec end writes the exact machine maximum', async () => {
    const update = await show(lineLayer, { display_unit: 'inches', speed_time_unit: 'seconds' });
    const slider = screen.getByRole('slider', { name: 'Speed (in/sec)' }) as HTMLInputElement;
    fireEvent.change(slider, { target: { value: slider.max } });
    fireEvent.pointerUp(slider);
    expect(update).toHaveBeenCalledWith(LINE_LAYER_ID, ENTRY, { speed_mm_min: 6000 });
  });

  it('an empty number box is rejected and writes nothing', async () => {
    const update = await show(lineLayer);
    const field = screen.getByRole('spinbutton', { name: 'Speed (mm/min)' });
    fireEvent.change(field, { target: { value: '' } });
    fireEvent.blur(field);
    expect(update).not.toHaveBeenCalled();
  });

  it('keeps min, max and steps in display units', async () => {
    await show(lineLayer, INCHES);
    const field = screen.getByRole('spinbutton', { name: 'Speed (in/min)' });
    const slider = screen.getByRole('slider', { name: 'Speed (in/min)' });
    expect(field).toHaveAttribute('step', '1');
    expect(slider).toHaveAttribute('step', 'any');
    expect(Number(slider.getAttribute('max'))).toBeCloseTo(6000 / 25.4, 1);
  });
});

describe('Power', () => {
  it('commits on change, the same in mm and inches (no unit)', async () => {
    let update = await show(lineLayer);
    fireEvent.change(screen.getByRole('spinbutton', { name: 'Power (%)' }), { target: { value: '55' } });
    expect(update).toHaveBeenCalledWith(LINE_LAYER_ID, ENTRY, { power_percent: 55 });
    resetDesignStores();
    update = await show(lineLayer, INCHES);
    fireEvent.change(screen.getByRole('slider', { name: 'Power (%)' }), { target: { value: '40' } });
    fireEvent.pointerUp(screen.getByRole('slider', { name: 'Power (%)' }));
    expect(update).toHaveBeenCalledWith(LINE_LAYER_ID, ENTRY, { power_percent: 40 });
  });

  it('an empty number box is rejected and writes nothing', async () => {
    const update = await show(lineLayer);
    fireEvent.change(screen.getByRole('spinbutton', { name: 'Power (%)' }), { target: { value: '' } });
    expect(update).not.toHaveBeenCalled();
  });

  it('BSL galvo: commits once on blur, clamped to 100 (step 1 for the default fiber source)', async () => {
    const update = await show(galvoBsl);
    const field = screen.getByRole('spinbutton', { name: 'Power (%)' });
    expect(field).toHaveAttribute('step', '1');
    fireEvent.change(field, { target: { value: '150' } });
    expect(update).not.toHaveBeenCalled();
    fireEvent.blur(field);
    expect(update).toHaveBeenCalledTimes(1);
    expect(update).toHaveBeenCalledWith(LINE_LAYER_ID, ENTRY, { power_percent: 100 });
  });

  it('BSL galvo: Escape reverts a typed value', async () => {
    const update = await show(galvoBsl);
    const field = screen.getByRole('spinbutton', { name: 'Power (%)' }) as HTMLInputElement;
    const before = field.value;
    fireEvent.change(field, { target: { value: '12' } });
    fireEvent.keyDown(field, { key: 'Escape' });
    expect(field.value).toBe(before);
    fireEvent.blur(field);
    expect(update).not.toHaveBeenCalled();
  });
});

describe('Passes', () => {
  it('commits on change into the vector settings of a line entry', async () => {
    const update = await show(lineLayer);
    fireEvent.change(screen.getByRole('spinbutton', { name: 'Passes' }), { target: { value: '3' } });
    expect(update).toHaveBeenCalledWith(LINE_LAYER_ID, ENTRY, expect.objectContaining({
      vector_settings: expect.objectContaining({ passes: 3 }),
    }));
  });

  it('the slider commits into the raster settings of a fill entry, in inches too', async () => {
    const update = await show(fillLayer, INCHES);
    const slider = screen.getByRole('slider', { name: 'Passes' });
    expect(slider).toHaveAttribute('min', '1');
    expect(slider).toHaveAttribute('max', '50');
    fireEvent.change(slider, { target: { value: '4' } });
    fireEvent.pointerUp(slider);
    expect(update).toHaveBeenCalledWith(LINE_LAYER_ID, ENTRY, expect.objectContaining({
      raster_settings: expect.objectContaining({ passes: 4 }),
    }));
  });

  it('an empty number box is rejected and writes nothing', async () => {
    const update = await show(lineLayer);
    fireEvent.change(screen.getByRole('spinbutton', { name: 'Passes' }), { target: { value: '' } });
    expect(update).not.toHaveBeenCalled();
  });
});

describe('Min Power', () => {
  const ruida = () => makeMachineProfile({ id: 'ruida', firmware_type: 'ruida' });

  it('commits on blur and caps minimum power at the layer power', async () => {
    const update = await show(onProfile(ruida()));
    const field = screen.getByRole('spinbutton', { name: 'Min Power (%)' });
    fireEvent.change(field, { target: { value: '15' } });
    expect(update).not.toHaveBeenCalled();
    fireEvent.blur(field);
    expect(update).toHaveBeenLastCalledWith(LINE_LAYER_ID, ENTRY, { power_min_percent: 15 });
    fireEvent.change(field, { target: { value: '150' } });
    fireEvent.keyDown(field, { key: 'Enter' });
    expect(update).toHaveBeenLastCalledWith(LINE_LAYER_ID, ENTRY, { power_min_percent: 80 });
  });
});

describe('Z offset', () => {
  it('mm: commits on blur', async () => {
    const update = await show(onProfile(zProfile()));
    const field = screen.getByRole('spinbutton', { name: 'Z Offset (mm)' });
    fireEvent.change(field, { target: { value: '2.5' } });
    expect(update).not.toHaveBeenCalled();
    fireEvent.blur(field);
    expect(update).toHaveBeenCalledWith(LINE_LAYER_ID, ENTRY, { z_offset_mm: 2.5 });
  });

  it('inches: the same offset converts to mm on Enter', async () => {
    const update = await show(onProfile(zProfile()), INCHES);
    const field = screen.getByRole('spinbutton', { name: 'Z Offset (in)' });
    fireEvent.change(field, { target: { value: '0.1' } });
    fireEvent.keyDown(field, { key: 'Enter' });
    expect(update).toHaveBeenCalledTimes(1);
    expect(update.mock.calls[0][2].z_offset_mm).toBeCloseTo(2.54, 6);
  });

  it('a value past 100 mm is clamped to 100 mm, in mm and in inches', async () => {
    let update = await show(onProfile(zProfile()));
    let field = screen.getByRole('spinbutton', { name: 'Z Offset (mm)' });
    fireEvent.change(field, { target: { value: '200' } });
    fireEvent.blur(field);
    expect(update).toHaveBeenCalledWith(LINE_LAYER_ID, ENTRY, { z_offset_mm: 100 });
    resetDesignStores();
    update = await show(onProfile(zProfile()), INCHES);
    field = screen.getByRole('spinbutton', { name: 'Z Offset (in)' });
    expect(field).toHaveAttribute('step', '0.005');
    fireEvent.change(field, { target: { value: '-10' } });
    fireEvent.blur(field);
    expect(update.mock.calls[0][2].z_offset_mm).toBeCloseTo(-100, 6);
  });

  it('Escape reverts a typed value', async () => {
    const update = await show(onProfile(zProfile()));
    const field = screen.getByRole('spinbutton', { name: 'Z Offset (mm)' });
    fireEvent.change(field, { target: { value: '7' } });
    fireEvent.keyDown(field, { key: 'Escape' });
    fireEvent.blur(field);
    expect(update).not.toHaveBeenCalled();
  });

  it('BSL galvo labels it the simulated Z offset', async () => {
    await show(() => {
      useMachineStore.setState({ profiles: [bslProfile()], activeProfileId: 'bsl' });
      useProjectStore.setState({ project: makeProject({ layers: [lineLayerData()], objects: [rect()] }), selectedLayerId: LINE_LAYER_ID });
    });
    expect(screen.getByRole('spinbutton', { name: 'Z offset for simulation (mm)' })).toBeInTheDocument();
  });
});
