import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { SubLayerStack } from '../SubLayerStack';
import { MarkingSummary } from '../../machine/MarkingSummary';
import { useProjectStore } from '../../../stores/projectStore';
import { useMachineStore } from '../../../stores/machineStore';
import { useUiStore } from '../../../stores/uiStore';
import { projectService } from '../../../services/projectService';
import {
  makeLayer,
  makeMachineProfile,
  makeProject,
  makeRasterSettings,
} from '../../../test-utils/projectFixtures';
import type { CutEntry, Layer } from '../../../types/project';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null) }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));

const initialProject = useProjectStore.getState();
const initialMachine = useMachineStore.getState();
const initialUi = useUiStore.getState();

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  useProjectStore.setState(initialProject, true);
  useMachineStore.setState(initialMachine, true);
  useUiStore.setState(initialUi, true);
});

function useProfile(galvo: boolean) {
  const profile = makeMachineProfile({
    id: 'p1',
    ...(galvo && {
      galvo: { field_width_mm: 110, field_height_mm: 110, sources: [{ id: 'fiber', kind: 'fiber' }] },
    }),
  } as Parameters<typeof makeMachineProfile>[0]);
  useMachineStore.setState({ profiles: [profile], activeProfileId: 'p1' });
}

function entry(id: string, overrides: Partial<CutEntry> = {}): CutEntry {
  return { ...makeLayer().entries[0], id, ...overrides };
}

function show(layer: Partial<Layer> & { entries: CutEntry[] }) {
  const updateLayer = vi.fn().mockResolvedValue(true);
  useProjectStore.setState({
    project: makeProject({ layers: [makeLayer({ id: 'l1', ...layer })], objects: [], assets: [] }),
    selectedLayerId: 'l1',
    updateLayer,
  });
  render(<SubLayerStack layerId="l1" />);
  return updateLayer;
}

const box = () => screen.queryByTestId('sub-layer-global-passes');
const hint = () => screen.queryByTestId('sub-layer-global-passes-hint');

describe('Global passes in the sub-layer stack', () => {
  it('is offered on a galvo layer with a stack and saves the number of rounds', () => {
    useProfile(true);
    const updateLayer = show({ entries: [entry('a'), entry('b')] });
    const input = screen.getByLabelText('Global passes');
    expect(input).toHaveProperty('value', '1');
    expect(hint()).toBeNull();
    fireEvent.change(input, { target: { value: '20' } });
    fireEvent.blur(input);
    expect(updateLayer).toHaveBeenCalledWith('l1', { global_passes: 20 });
  });

  it('says what a value above one does', () => {
    useProfile(true);
    show({ entries: [entry('a'), entry('b')], global_passes: 20 });
    expect(hint()?.textContent).toBe('Repeats the enabled sub-layers in order, 20 times.');
  });

  it('stays out of the way with a single sub-layer unless a value is in effect', () => {
    useProfile(true);
    show({ entries: [entry('a')] });
    expect(box()).toBeNull();
    cleanup();
    show({ entries: [entry('a')], global_passes: 5 });
    expect(box()).not.toBeNull();
  });

  it('is not shown on gantry machines', () => {
    useProfile(false);
    show({ entries: [entry('a'), entry('b')], global_passes: 5 });
    expect(box()).toBeNull();
  });

  it('repeats a 3D Sliced sub-layer like any other, with the usual hint', () => {
    useProfile(true);
    const sliced = entry('b', {
      operation: 'image',
      raster_settings: makeRasterSettings({ mode: 'depth_map' }),
    });
    const updateLayer = show({ entries: [entry('a'), sliced], global_passes: 20 });
    expect(hint()?.textContent).toBe('Repeats the enabled sub-layers in order, 20 times.');
    const input = screen.getByLabelText('Global passes');
    expect(input).toHaveProperty('disabled', false);
    fireEvent.change(input, { target: { value: '3' } });
    fireEvent.blur(input);
    expect(updateLayer).toHaveBeenCalledWith('l1', { global_passes: 3 });
  });
});

describe('Global passes in copied layer settings', () => {
  it('snapshots the image settings and source without copying the entry ID', () => {
    const raster = makeRasterSettings({ mode: 'jarvis', invert: true });
    const source = makeLayer({ id: 'src', entries: [entry('a', {
      operation: 'image', raster_settings: raster, gcode_source_id: 'diode',
    })] });
    useProjectStore.setState({ project: makeProject({ layers: [source] }) });
    useProjectStore.getState().copyLayerSettings('src');
    raster.invert = false;
    const snapshot = useUiStore.getState().layerSettingsClipboard![0];
    expect(snapshot).not.toHaveProperty('id');
    expect(snapshot.gcode_source_id).toBe('diode');
    expect(snapshot.raster_settings?.invert).toBe(true);
  });

  it('travels with the sub-layers in one paste', async () => {
    const source = makeLayer({ id: 'src', entries: [entry('a'), entry('b')], global_passes: 20 });
    const target = makeLayer({ id: 'dst', entries: [entry('c')] });
    useProjectStore.setState({ project: makeProject({ layers: [source, target] }) });
    const paste = vi.spyOn(projectService, 'pasteLayerEntries')
      .mockResolvedValue({ ...target, entries: source.entries, global_passes: 20 });
    useProjectStore.getState().copyLayerSettings('src');
    await useProjectStore.getState().pasteLayerSettings('dst');
    expect(paste).toHaveBeenCalledTimes(1);
    expect(paste).toHaveBeenCalledWith('dst', expect.any(Array), 20, 0);
  });
});

describe('Global passes outside the stack', () => {
  it('does not send a change when one round is set on a layer that already has one', async () => {
    const layer = makeLayer({ id: 'l1', entries: [entry('a'), entry('b')] });
    useProjectStore.setState({ project: makeProject({ layers: [layer] }) });
    const update = vi.spyOn(projectService, 'updateLayer').mockResolvedValue({ ...layer, global_passes: 20 });
    expect(await useProjectStore.getState().updateLayer('l1', { global_passes: 1 })).toBe(false);
    expect(update).not.toHaveBeenCalled();
    expect(await useProjectStore.getState().updateLayer('l1', { global_passes: 20 })).toBe(true);
    expect(update).toHaveBeenCalledWith('l1', { global_passes: 20 });
  });

  it('shows in the marking summary on a galvo laser', () => {
    const galvo = makeMachineProfile({
      id: 'p1',
      galvo: { field_width_mm: 110, field_height_mm: 110, sources: [{ id: 'fiber', kind: 'fiber' }] },
    } as Parameters<typeof makeMachineProfile>[0]);
    const layer = makeLayer({ id: 'l1', entries: [entry('a'), entry('b')], global_passes: 20 });
    render(<MarkingSummary layers={[layer]} profile={galvo} />);
    expect(screen.getAllByTestId('marking-global-passes')[0].textContent).toContain('Global passes 20');
    cleanup();
    render(<MarkingSummary layers={[{ ...layer, global_passes: 1 }]} profile={galvo} />);
    expect(screen.queryByTestId('marking-global-passes')).toBeNull();
  });
});
