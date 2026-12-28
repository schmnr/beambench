import { afterEach, describe, expect, it, vi } from 'vitest';
import '@testing-library/jest-dom/vitest';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { SubLayerStack } from '../SubLayerStack';
import { useProjectStore } from '../../../stores/projectStore';
import { useMachineStore } from '../../../stores/machineStore';
import { useUiStore } from '../../../stores/uiStore';
import { chooseOptionByValue } from '../../../test-utils/selectHelpers';
import { makeLayer, makeMachineProfile, makeProject } from '../../../test-utils/projectFixtures';
import type { CutEntry } from '../../../types/project';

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

function renderEntry(firmware: string, twoTubes: boolean, overrides: Partial<CutEntry> = {}) {
  const profile = makeMachineProfile({ id: 'p1', firmware_type: firmware, ruida_two_tubes: twoTubes });
  useMachineStore.setState({ profiles: [profile], activeProfileId: 'p1' });
  const updateCutEntry = vi.fn().mockResolvedValue(true);
  const entry = { ...makeLayer().entries[0], id: 'e1', power_percent: 60, power_min_percent: 10, ...overrides };
  useProjectStore.setState({
    project: makeProject({ layers: [makeLayer({ id: 'l1', entries: [entry] })], objects: [], assets: [] }),
    selectedLayerId: 'l1',
    updateCutEntry,
  });
  render(<SubLayerStack layerId="l1" />);
  return updateCutEntry;
}

const commit = (testId: string, value: string) => {
  const input = screen.getByTestId(testId);
  const field = input.matches('input[type="number"], input[type="text"]')
    ? input
    : input.querySelector('input[type="number"], input[type="text"]') ?? input;
  fireEvent.change(field, { target: { value } });
  fireEvent.blur(field);
};

describe('laser tube of a layer', () => {
  it('is offered only on a Ruida laser with two tubes', () => {
    renderEntry('grbl', true);
    expect(screen.queryByTestId('laser-tube-control')).toBeNull();
    cleanup();
    renderEntry('ruida', false);
    expect(screen.queryByTestId('laser-tube-control')).toBeNull();
    cleanup();
    renderEntry('ruida', true);
    expect(screen.getByTestId('laser-tube-control')).toBeTruthy();
    expect(screen.queryByTestId('sub-layer-tube-2-min-power-e1')).toBeNull();
  });

  it('saves the tube, and the first one as no choice at all', async () => {
    const update = renderEntry('ruida', true);
    await chooseOptionByValue('Laser tube', 'second');
    expect(update).toHaveBeenLastCalledWith('l1', 'e1', { laser_tube: { tube: 'second' } });
    cleanup();

    const back = renderEntry('ruida', true, { laser_tube: { tube: 'second' } });
    await chooseOptionByValue('Laser tube', 'first');
    expect(back).toHaveBeenLastCalledWith('l1', 'e1', { laser_tube: null });
  });

  it('sends only the tube selection so the backend restores the saved powers', async () => {
    const update = renderEntry('ruida', true, {
      laser_tube: { tube: 'both', second: { power_percent: 85, power_min_percent: 20 } },
    });
    await chooseOptionByValue('Laser tube', 'second');
    expect(update).toHaveBeenLastCalledWith('l1', 'e1', { laser_tube: { tube: 'second' } });
  });

  it('gives the second tube its own powers while both burn', () => {
    const update = renderEntry('ruida', true, { laser_tube: { tube: 'both' } });
    // Until it has its own, the second tube shows and follows the layer's.
    expect(screen.getByTestId('sub-layer-tube-2-min-power-e1')).toHaveValue(10);
    commit('sub-layer-tube-2-min-power-e1', '15');
    expect(update).toHaveBeenLastCalledWith('l1', 'e1', {
      laser_tube: { tube: 'both', second: { power_percent: 60, power_min_percent: 15 } },
    });
  });

  it('keeps the second minimum at or below its power', async () => {
    const update = renderEntry('ruida', true, {
      laser_tube: { tube: 'both', second: { power_percent: 40, power_min_percent: 30 } },
    });
    const slider = screen.getByTestId('sub-layer-tube-2-power-slider-e1');
    fireEvent.change(slider, { target: { value: '20' } });
    await act(async () => { fireEvent.pointerUp(slider); });
    expect(update).toHaveBeenLastCalledWith('l1', 'e1', {
      laser_tube: { tube: 'both', second: { power_percent: 20, power_min_percent: 20 } },
    });
  });

  it('keeps the second minimum while a new power is typed', async () => {
    const update = renderEntry('ruida', true, {
      laser_tube: { tube: 'both', second: { power_percent: 60, power_min_percent: 30 } },
    });
    const field = screen.getByLabelText('Tube 2 Power (%)', { selector: 'input[type="number"]' });
    fireEvent.change(field, { target: { value: '5' } });
    fireEvent.change(field, { target: { value: '50' } });
    await act(async () => { fireEvent.blur(field); });
    expect(update).toHaveBeenLastCalledWith('l1', 'e1', {
      laser_tube: { tube: 'both', second: { power_percent: 50, power_min_percent: 30 } },
    });
    expect(update).toHaveBeenCalledOnce();
  });

  it('shows an imported tube choice on a laser with one tube, with the reason it does nothing', () => {
    renderEntry('ruida', false, { laser_tube: { tube: 'second' } });
    expect(screen.getByTestId('laser-tube-control')).toBeTruthy();
    expect(screen.getByTestId('laser-tube-one-tube').textContent).toContain('Two laser tubes');
  });
});
