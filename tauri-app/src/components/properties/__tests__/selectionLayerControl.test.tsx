import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { SelectionLayerControl } from '../SelectionLayerControl';
import { useProjectStore } from '../../../stores/projectStore';
import { makeLayer, makeProject, makeProjectObject } from '../../../test-utils/projectFixtures';
import type { ProjectObject } from '../../../types/project';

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

function layerSelect() {
  return screen.getByLabelText('Layer') as HTMLSelectElement;
}

describe('SelectionLayerControl with a group selected', () => {
  it('shows the layer of the artwork inside the group, not of its frame', () => {
    const { project, group } = groupedProject();
    useProjectStore.setState({ project });

    render(<SelectionLayerControl objects={[group]} />);

    expect(layerSelect().value).toBe('l2');
  });

  it('offers only layers that can hold the artwork inside the group', () => {
    const { project, group } = groupedProject(rasterData, 'img');
    useProjectStore.setState({ project });

    render(<SelectionLayerControl objects={[group]} />);

    expect(layerSelect().value).toBe('img');
    expect([...layerSelect().options].map((option) => option.value)).toEqual(['img']);
  });

  it('asks to move the group, which carries its artwork', () => {
    const { project, group } = groupedProject();
    const reassignLayer = vi.fn().mockResolvedValue(true);
    useProjectStore.setState({ project, reassignLayer });

    render(<SelectionLayerControl objects={[group]} />);
    fireEvent.change(layerSelect(), { target: { value: 'l1' } });

    expect(reassignLayer).toHaveBeenCalledWith(['group'], 'l1');
  });
});
