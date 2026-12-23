import '@testing-library/jest-dom/vitest';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { SelectionLayerControl } from '../SelectionLayerControl';
import { useProjectStore } from '../../../stores/projectStore';
import { makeLayer, makeProject, makeProjectObject } from '../../../test-utils/projectFixtures';
import type { ProjectObject } from '../../../types/project';
import {
  chooseOptionByValueSync,
  optionLabels,
  optionValues,
  selectedOptionLabel,
  selectedOptionValue,
} from '../../../test-utils/selectHelpers';

const initialState = useProjectStore.getState();

afterEach(() => {
  cleanup();
  useProjectStore.setState(initialState, true);
});

const rasterData = {
  type: 'raster_image',
  asset_key: 'img',
  original_width_px: 10,
  original_height_px: 10,
} as ProjectObject['data'];

function groupedProject(memberData?: ProjectObject['data'], memberLayer = 'l2') {
  const member = makeProjectObject({
    id: 'member',
    layer_id: memberLayer,
    ...(memberData ? { data: memberData } : {}),
  });
  const nested = makeProjectObject({
    id: 'nested',
    layer_id: 'l1',
    data: { type: 'group', children: ['member'] },
  });
  // The group record sits on l1; the artwork inside it is what gets cut.
  const group = makeProjectObject({
    id: 'group',
    layer_id: 'l1',
    data: { type: 'group', children: ['nested'] },
  });
  const project = makeProject({
    layers: [
      makeLayer({ id: 'l1', name: 'L1', operation: 'line' }),
      makeLayer({ id: 'l2', name: 'L2', operation: 'cut', order_index: 1 }),
      makeLayer({ id: 'img', name: 'Photo', operation: 'image', order_index: 2 }),
    ],
    objects: [member, nested, group],
  });
  return { project, group };
}

describe('SelectionLayerControl with a group selected', () => {
  it('shows the layer of the artwork inside the group, not of its frame', () => {
    const { project, group } = groupedProject();
    useProjectStore.setState({ project });

    render(<SelectionLayerControl objects={[group]} />);

    expect(selectedOptionValue('Layer')).toBe('l2');
  });

  it('offers only layers that can hold the artwork inside the group', () => {
    const { project, group } = groupedProject(rasterData, 'img');
    useProjectStore.setState({ project });

    render(<SelectionLayerControl objects={[group]} />);

    expect(selectedOptionValue('Layer')).toBe('img');
    expect(optionValues('Layer')).toEqual(['img']);
  });

  it('asks to move the group, which carries its artwork', () => {
    const { project, group } = groupedProject();
    const reassignLayer = vi.fn().mockResolvedValue(true);
    useProjectStore.setState({ project, reassignLayer });

    render(<SelectionLayerControl objects={[group]} />);
    chooseOptionByValueSync('Layer', 'l1');

    expect(reassignLayer).toHaveBeenCalledWith(['group'], 'l1');
  });
});

describe('SelectionLayerControl as a themed Select', () => {
  function twoLayerProject() {
    const a = makeProjectObject({ id: 'a', layer_id: 'l1' });
    const b = makeProjectObject({ id: 'b', layer_id: 'l2' });
    const project = makeProject({
      layers: [
        makeLayer({ id: 'l1', name: 'L1', operation: 'line', color_tag: '#ff0000' }),
        makeLayer({ id: 'l2', name: 'L2', operation: 'cut', order_index: 1, color_tag: '#00ff00' }),
        makeLayer({ id: 'img', name: 'Photo', operation: 'image', order_index: 2, color_tag: '#0000ff' }),
      ],
      objects: [a, b],
    });
    return { project, a, b };
  }

  it('lists "{name} · {operation}" in layer order with each layer colour dot, and shows the chosen layer\'s dot', () => {
    const { project, a } = twoLayerProject();
    useProjectStore.setState({ project });
    render(<SelectionLayerControl objects={[a]} />);

    const trigger = screen.getByRole('combobox', { name: 'Layer' });
    expect(selectedOptionLabel('Layer')).toBe('L1 · Line');
    expect(trigger.querySelector<HTMLElement>('[data-color-dot]')?.style.backgroundColor).toBe('rgb(255, 0, 0)');
    // Image layers do not take a vector object.
    expect(optionLabels('Layer')).toEqual(['L1 · Line', 'L2 · Cut']);
    fireEvent.click(trigger);
    const l2 = within(screen.getByRole('listbox')).getByRole('option', { name: 'L2 · Cut' });
    expect(l2.querySelector<HTMLElement>('[data-color-dot]')?.style.backgroundColor).toBe('rgb(0, 255, 0)');
  });

  it('re-picking the layer already shown writes nothing', () => {
    const { project, a } = twoLayerProject();
    const reassignLayer = vi.fn().mockResolvedValue(true);
    useProjectStore.setState({ project, reassignLayer });
    render(<SelectionLayerControl objects={[a]} />);

    chooseOptionByValueSync('Layer', 'l1');
    expect(reassignLayer).not.toHaveBeenCalled();
    chooseOptionByValueSync('Layer', 'l2');
    expect(reassignLayer).toHaveBeenCalledWith(['a'], 'l2');
  });

  it('an object on a layer it cannot be offered shows the first layer, as the native select did, never a blank trigger', () => {
    const { project, a } = twoLayerProject();
    const onImage = { ...a, layer_id: 'img' };
    const reassignLayer = vi.fn().mockResolvedValue(true);
    useProjectStore.setState({ project: { ...project, objects: [onImage] }, reassignLayer });
    render(<SelectionLayerControl objects={[onImage]} />);

    expect(selectedOptionLabel('Layer')).toBe('L1 · Line');
    expect(selectedOptionValue('Layer')).toBe('l1');
    // As with the native select, picking the option already shown changes nothing.
    chooseOptionByValueSync('Layer', 'l1');
    expect(reassignLayer).not.toHaveBeenCalled();
    chooseOptionByValueSync('Layer', 'l2');
    expect(reassignLayer).toHaveBeenCalledWith(['a'], 'l2');
  });

  it('a selection on two layers shows Mixed first, which cannot be chosen', () => {
    const { project, a, b } = twoLayerProject();
    const reassignLayer = vi.fn().mockResolvedValue(true);
    useProjectStore.setState({ project, reassignLayer });
    render(<SelectionLayerControl objects={[a, b]} />);

    expect(selectedOptionLabel('Layer')).toBe('Mixed');
    expect(selectedOptionValue('Layer')).toBe('__mixed_layer__');
    expect(optionLabels('Layer')).toEqual(['Mixed', 'L1 · Line', 'L2 · Cut']);
    chooseOptionByValueSync('Layer', '__mixed_layer__');
    expect(reassignLayer).not.toHaveBeenCalled();
    expect(screen.getByRole('option', { name: 'Mixed' })).toHaveAttribute('aria-disabled', 'true');
    expect(screen.getByRole('combobox', { name: 'Layer' }).querySelector('[data-color-dot]')).toBeNull();
  });

  it('offers image steps after a vector step when moving a linked image', () => {
    const source = makeProjectObject({ id: 'photo', layer_id: 'image', data: rasterData });
    const clone = makeProjectObject({ id: 'copy', layer_id: 'image', data: { type: 'virtual_clone', source_id: 'photo' } });
    const image = makeLayer({ id: 'image', operation: 'image' });
    const stack = makeLayer({ id: 'stack', operation: 'line' });
    stack.entries.push({ ...image.entries[0], id: 'image-step' });
    const vector = makeLayer({ id: 'vector', operation: 'line' });
    const project = makeProject({ objects: [source, clone], layers: [image, stack, vector] });
    useProjectStore.setState({ project });
    render(<SelectionLayerControl objects={[clone]} />);
    expect(optionValues('Layer')).toEqual(['image', 'stack']);
  });

  it('keeps the assignment help line', () => {
    const { project, a } = twoLayerProject();
    useProjectStore.setState({ project });
    render(<SelectionLayerControl objects={[a]} />);
    expect(screen.getByText(/Moves only the selected object\(s\)/)).toHaveAttribute('data-property-helper');
  });
});
