import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { SubLayerStack } from '../SubLayerStack';
import { MarkingSummary } from '../../machine/MarkingSummary';
import { useProjectStore } from '../../../stores/projectStore';
import { useMachineStore } from '../../../stores/machineStore';
import { useAppStore } from '../../../stores/appStore';
import { useUiStore } from '../../../stores/uiStore';
import { projectService } from '../../../services/projectService';
import { machineCapabilities } from '../../../utils/machineCapabilities';
import { wrapBackendError as toUserFacingError } from '../../../i18n/errors';
import {
  makeLayer,
  makeMachineProfile,
  makeProject,
  makeRasterSettings,
} from '../../../test-utils/projectFixtures';
import type { CutEntry, Layer } from '../../../types/project';
import type { MachineProfile } from '../../../types/machine';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null) }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));

const initialProject = useProjectStore.getState();
const initialMachine = useMachineStore.getState();
const initialApp = useAppStore.getState();
const initialUi = useUiStore.getState();

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  useProjectStore.setState(initialProject, true);
  useMachineStore.setState(initialMachine, true);
  useAppStore.setState(initialApp, true);
  useUiStore.setState(initialUi, true);
});

type Galvo = NonNullable<MachineProfile['galvo']>;

/** A galvo laser whose lift has been calibrated, or one changed by `galvo`. */
function bsl(galvo: Partial<Galvo> = {}, profile: Partial<MachineProfile> = {}) {
  return makeMachineProfile({
    id: 'p1',
    firmware_type: 'bsl',
    ...profile,
    galvo: {
      field_width_mm: 110, field_height_mm: 110, sources: [{ id: 'fiber', kind: 'fiber' }],
      g3_z_axis_index: 1, g3_lift_half_mm_pulses: -3200, ...galvo,
    },
  } as Parameters<typeof makeMachineProfile>[0]);
}

const otherGalvo = () => makeMachineProfile({
  id: 'p1',
  galvo: { field_width_mm: 110, field_height_mm: 110, sources: [{ id: 'fiber', kind: 'fiber' }] },
} as Parameters<typeof makeMachineProfile>[0]);

function entry(id: string, overrides: Partial<CutEntry> = {}): CutEntry {
  return { ...makeLayer().entries[0], id, ...overrides };
}

function show(
  profile: MachineProfile,
  layer: Partial<Layer> & { entries: CutEntry[] },
  store: Partial<ReturnType<typeof useProjectStore.getState>> = {},
) {
  useMachineStore.setState({ profiles: [profile], activeProfileId: 'p1' });
  const updateLayer = vi.fn().mockResolvedValue(true);
  useProjectStore.setState({
    project: makeProject({ layers: [makeLayer({ id: 'l1', ...layer })], objects: [], assets: [] }),
    selectedLayerId: 'l1',
    updateLayer,
    ...store,
  });
  render(<SubLayerStack layerId="l1" />);
  return updateLayer;
}

const field = () => screen.queryByTestId('sub-layer-focus-step') as HTMLInputElement | null;
const hint = () => screen.queryByTestId('sub-layer-focus-step-hint');

describe('Which lasers can step the focus', () => {
  it('is only a galvo laser with a calibrated lift on its second axis', () => {
    expect(machineCapabilities(bsl()).focusStep).toBe(true);
    expect(machineCapabilities(bsl({ g3_lift_half_mm_pulses: 3200 })).focusStep).toBe(true);
    expect(machineCapabilities(bsl({ g3_lift_half_mm_pulses: null })).focusStep).toBe(false);
    expect(machineCapabilities(bsl({ g3_lift_half_mm_pulses: 100 })).focusStep).toBe(false);
    expect(machineCapabilities(bsl({ g3_lift_half_mm_pulses: 9000 })).focusStep).toBe(false);
    expect(machineCapabilities(bsl({ g3_z_axis_index: 0 })).focusStep).toBe(false);
    expect(machineCapabilities(bsl({ other_bsl_machine: true })).focusStep).toBe(false);
    expect(machineCapabilities(bsl({}, { rotary_enabled: true })).focusStep).toBe(false);
    expect(machineCapabilities(otherGalvo()).focusStep).toBe(false);
    expect(machineCapabilities(makeMachineProfile({ id: 'p1' })).focusStep).toBe(false);
  });
});

describe('Focus step in the sub-layer stack', () => {
  it('is offered with Global passes even for one sub-layer, and saves millimetres', () => {
    const updateLayer = show(bsl(), { entries: [entry('a')] });
    expect(screen.getByLabelText('Global passes')).not.toBeNull();
    const input = screen.getByLabelText('Focus step per round (mm)');
    expect(input).toHaveProperty('value', '0');
    expect(hint()).toBeNull();
    fireEvent.change(input, { target: { value: '0.05' } });
    fireEvent.blur(input);
    expect(updateLayer).toHaveBeenCalledWith('l1', { focus_step_mm: 0.05 });
    cleanup();
    const clear = show(bsl(), { entries: [entry('a')], focus_step_mm: 0.05 });
    fireEvent.change(field()!, { target: { value: '0' } });
    fireEvent.blur(field()!);
    expect(clear).toHaveBeenCalledWith('l1', { focus_step_mm: 0 });
  });

  it('says how far the focus moves and that the lift comes back', () => {
    show(bsl(), { entries: [entry('a')], global_passes: 21, focus_step_mm: 0.1 });
    expect(hint()?.textContent).toBe(
      'Lowers the focus toward the material by 0.1 mm after each round, 2 mm in total. '
      + 'The lift returns to its starting height after the job.');
  });

  it('asks for more than one round before a step can do anything', () => {
    show(bsl(), { entries: [entry('a')], focus_step_mm: 0.1 });
    expect(hint()?.textContent).toBe('Set Global passes above 1 to step the focus.');
  });

  it('warns before the job would be refused for moving too far', () => {
    show(bsl(), { entries: [entry('a')], global_passes: 102, focus_step_mm: 0.1 });
    expect(hint()?.textContent).toBe(
      'The focus would move 10.1 mm in total. The most allowed is 10 mm. '
      + 'Use a smaller step or fewer global passes.');
    cleanup();
    // Exactly at the limit is allowed.
    show(bsl(), { entries: [entry('a')], global_passes: 101, focus_step_mm: 0.1 });
    expect(hint()?.textContent).toContain('10 mm in total');
  });

  it('works in inches', () => {
    useAppStore.setState({ settings: { ...useAppStore.getState().settings!, display_unit: 'inches' } });
    const updateLayer = show(bsl(), { entries: [entry('a')], global_passes: 11, focus_step_mm: 0.254 });
    const input = screen.getByLabelText('Focus step per round (in)');
    expect(input).toHaveProperty('value', '0.01');
    expect(hint()?.textContent).toContain('by 0.01 in after each round, 0.1 in in total');
    fireEvent.change(input, { target: { value: '0.002' } });
    fireEvent.blur(input);
    expect(updateLayer.mock.calls[0][1].focus_step_mm).toBeCloseTo(0.0508, 6);
    // More than the largest step is held to it.
    fireEvent.change(input, { target: { value: '5' } });
    fireEvent.blur(input);
    expect(updateLayer.mock.calls[1][1].focus_step_mm).toBe(1);
  });

  it('is hidden on a laser that cannot step the focus, unless the layer carries a step', () => {
    show(otherGalvo(), { entries: [entry('a'), entry('b')] });
    expect(field()).toBeNull();
    cleanup();
    show(otherGalvo(), { entries: [entry('a')], global_passes: 5, focus_step_mm: 0.1 });
    // It can still be cleared, and is gone once it is.
    expect(field()?.disabled).toBe(false);
    expect(hint()?.textContent).toBe(
      'This laser cannot move its focus during a job, so the focus step is ignored.');
    cleanup();
    show(makeMachineProfile({ id: 'p1' }), { entries: [entry('a'), entry('b')], focus_step_mm: 0.1 });
    expect(field()).toBeNull();
  });

  it('can be used beside 3D Sliced, and counts what the sliced passes add', () => {
    const sliced = entry('b', {
      operation: 'image',
      raster_settings: makeRasterSettings({ mode: 'depth_map', depth_layers: 51, depth_focus_step_mm: 0.1 }),
    });
    show(bsl(), { entries: [sliced], global_passes: 21, focus_step_mm: 0.1 });
    expect(field()?.disabled).toBe(false);
    expect(hint()?.textContent).toContain('after each round, 2 mm in total');
    cleanup();
    // 5 mm of sliced passes and 5.1 mm of rounds is more than the lift may travel.
    show(bsl(), { entries: [sliced], global_passes: 52, focus_step_mm: 0.1 });
    expect(hint()?.textContent).toContain('The focus would move 10.1 mm in total.');
    cleanup();
    // A sliced sub-layer with its output off is not part of the job.
    show(bsl(), { entries: [entry('a'), { ...sliced, output_enabled: false }], global_passes: 52, focus_step_mm: 0.1 });
    expect(hint()?.textContent).toContain('Lowers the focus');
  });
});

describe('Focus step per pass of a 3D Sliced sub-layer', () => {
  const sliced = (raster: Parameters<typeof makeRasterSettings>[0] = {}) => entry('s', {
    operation: 'image',
    raster_settings: makeRasterSettings({ mode: 'depth_map', depth_layers: 101, ...raster }),
  });
  function showSliced(profile: MachineProfile, layer: Partial<Layer> & { entries: CutEntry[] }) {
    const updateCutEntry = vi.fn().mockResolvedValue(true);
    show(profile, layer, { updateCutEntry });
    return updateCutEntry;
  }
  const passField = () => screen.queryByTestId('depth-focus-step') as HTMLInputElement | null;
  const passHint = () => screen.queryByTestId('depth-focus-step-hint');

  it('is offered on a laser with a focus lift and saves millimetres', () => {
    const updateCutEntry = showSliced(bsl(), { entries: [sliced()] });
    const input = screen.getByLabelText('Focus step per pass (mm)');
    expect(input).toHaveProperty('value', '0');
    expect(passHint()).toBeNull();
    fireEvent.change(input, { target: { value: '0.02' } });
    fireEvent.blur(input);
    expect(updateCutEntry.mock.calls[0][2].raster_settings.depth_focus_step_mm).toBeCloseTo(0.02, 9);
  });

  it('says how far the focus moves, that small steps add up and that the lift comes back', () => {
    showSliced(bsl(), { entries: [sliced({ depth_focus_step_mm: 0.02 })] });
    expect(passHint()?.textContent).toBe(
      'Lowers the focus toward the material by 0.02 mm after each pass, 2 mm in total. '
      + 'Small steps add up until the lift can move. '
      + 'The lift returns to its starting height after the job.');
  });

  it('warns before the job would be refused for moving too far, rounds included', () => {
    showSliced(bsl(), { entries: [sliced({ depth_focus_step_mm: 0.11 })] });
    expect(passHint()?.textContent).toBe(
      'The focus would move 11 mm in total. The most allowed is 10 mm. Use a smaller step or fewer passes.');
    cleanup();
    showSliced(bsl(), { entries: [sliced({ depth_focus_step_mm: 0.1 })] });
    expect(passHint()?.textContent).toContain('10 mm in total. Small steps');
    cleanup();
    showSliced(bsl(), { entries: [sliced({ depth_focus_step_mm: 0.1 })], global_passes: 2, focus_step_mm: 0.5 });
    expect(passHint()?.textContent).toContain('The focus would move 10.5 mm in total.');
  });

  it('is hidden on a laser that cannot step the focus, unless the sub-layer carries a step', () => {
    showSliced(otherGalvo(), { entries: [sliced()] });
    expect(passField()).toBeNull();
    cleanup();
    showSliced(otherGalvo(), { entries: [sliced({ depth_focus_step_mm: 0.02 })] });
    expect(passField()?.disabled).toBe(false);
    expect(passHint()?.textContent).toBe(
      'This laser cannot move its focus during a job, so the focus step is ignored.');
  });
});

describe('Focus step outside the stack', () => {
  it('travels with copied layer settings in one paste', async () => {
    const source = makeLayer({ id: 'src', entries: [entry('a')], global_passes: 20, focus_step_mm: 0.05 });
    const target = makeLayer({ id: 'dst', entries: [entry('c')] });
    useProjectStore.setState({ project: makeProject({ layers: [source, target] }) });
    const paste = vi.spyOn(projectService, 'pasteLayerEntries')
      .mockResolvedValue({ ...target, entries: source.entries, global_passes: 20, focus_step_mm: 0.05 });
    useProjectStore.getState().copyLayerSettings('src');
    await useProjectStore.getState().pasteLayerSettings('dst');
    expect(paste).toHaveBeenCalledWith('dst', expect.any(Array), 20, 0.05);
  });

  it('does not send a change when no step is set on a layer without one', async () => {
    const layer = makeLayer({ id: 'l1', entries: [entry('a')] });
    useProjectStore.setState({ project: makeProject({ layers: [layer] }) });
    const update = vi.spyOn(projectService, 'updateLayer').mockResolvedValue({ ...layer, focus_step_mm: 0.05 });
    expect(await useProjectStore.getState().updateLayer('l1', { focus_step_mm: 0 })).toBe(false);
    expect(update).not.toHaveBeenCalled();
    expect(await useProjectStore.getState().updateLayer('l1', { focus_step_mm: 0.05 })).toBe(true);
    expect(update).toHaveBeenCalledWith('l1', { focus_step_mm: 0.05 });
  });

  it('shows in the marking summary only where it will happen', () => {
    const layer = makeLayer({ id: 'l1', entries: [entry('a')], global_passes: 20, focus_step_mm: 0.05 });
    render(<MarkingSummary layers={[layer]} profile={bsl()} />);
    expect(screen.getAllByTestId('marking-focus-step')[0].textContent).toContain('Focus step per round 0.05 mm');
    cleanup();
    render(<MarkingSummary layers={[{ ...layer, global_passes: 1 }]} profile={bsl()} />);
    expect(screen.queryByTestId('marking-focus-step')).toBeNull();
    cleanup();
    render(<MarkingSummary layers={[layer]} profile={otherGalvo()} />);
    expect(screen.queryByTestId('marking-focus-step')).toBeNull();
  });

  it('puts its refusals in plain words', () => {
    expect(toUserFacingError('[focus_step_too_far] x')).toContain('more than 10 mm in total');
    expect(toUserFacingError('[focus_step_invalid] x')).toContain('between 0 and 1 mm');
    expect(toUserFacingError('[focus_lift_failed] x')).toContain('The laser is off.');
    expect(toUserFacingError('[hatch_step_invalid] x')).toContain('between 0 and 180 degrees');
  });
});
