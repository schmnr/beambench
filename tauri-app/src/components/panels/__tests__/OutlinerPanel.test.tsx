import '@testing-library/jest-dom/vitest';
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { useProjectStore } from '../../../stores/projectStore';
import { useUiStore } from '../../../stores/uiStore';
import { makeLayer, makeProject, makeProjectObject } from '../../../test-utils/projectFixtures';
import {
  OutlinerPanel,
  resolveLayerDropIndex,
  resolveObjectDropBeforeId,
  topLevelObjectsForLayer,
} from '../OutlinerPanel';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null) }));

const initialProjectState = useProjectStore.getState();
const initialUiState = useUiStore.getState();

afterEach(() => {
  cleanup();
  useProjectStore.setState(initialProjectState, true);
  useUiStore.setState(initialUiState, true);
});

function makeOutlinerProject() {
  const black = makeLayer({ id: 'black', name: 'C00 (Line)', color_tag: '#000000', order_index: 0 });
  const red = makeLayer({ id: 'red', name: 'Red Fill', color_tag: '#ff0000', order_index: 1, operation: 'fill' });
  const child = makeProjectObject({ id: 'child', name: 'Grouped Circle', layer_id: 'black', z_index: 1 });
  const group = makeProjectObject({
    id: 'group',
    name: 'Logo Group',
    layer_id: 'black',
    z_index: 2,
    data: { type: 'group', children: ['child'] },
  });
  const loose = makeProjectObject({ id: 'loose', name: 'Loose Rectangle', layer_id: 'black', z_index: 0 });
  const target = makeProjectObject({ id: 'target', name: 'Red Circle', layer_id: 'red', z_index: 0 });
  return makeProject({ layers: [black, red], objects: [child, group, loose, target] });
}

function setupContentDrag(selectedObjectIds: string[] = []) {
  const project = makeOutlinerProject();
  const image = makeLayer({ id: 'image', operation: 'image' });
  project.layers.push(image, makeLayer({ id: 'tool', operation: 'tool' }));
  project.objects.push(makeProjectObject({
    id: 'photo', layer_id: 'image',
    data: { type: 'raster_image', asset_key: 'photo', original_width_px: 4, original_height_px: 4 },
  }));
  project.objects.push(makeProjectObject({
    id: 'clone', layer_id: 'image', data: { type: 'virtual_clone', source_id: 'photo' },
  }));
  project.objects.push(makeProjectObject({
    id: 'images', layer_id: 'image', data: { type: 'group', children: ['clone'] },
  }));
  const move = vi.fn().mockResolvedValue(true);
  useUiStore.setState({ workspaceMode: 'design' });
  useProjectStore.setState({ project, selectedObjectIds, moveObjectsInOutliner: move });
  render(<OutlinerPanel />);
  const dataTransfer = { effectAllowed: '', dropEffect: '', setData: vi.fn() };
  const row = (id: string) => screen.getByTestId('outliner-' + id);
  return {
    start: (id: string) => fireEvent.dragStart(row(id), { dataTransfer }),
    over: (id: string) => fireEvent.dragOver(row(id), { dataTransfer }),
    drop: (id: string) => fireEvent.drop(row(id), { dataTransfer }),
    dataTransfer, move,
  };
}

describe('OutlinerPanel', () => {
  it('shows layers, top-level objects, and expandable group contents', () => {
    useProjectStore.setState({ project: makeOutlinerProject(), selectedLayerId: 'black', selectedObjectIds: [] });

    render(<OutlinerPanel />);

    expect(screen.getByText('2 layers · 4 objects')).toBeDefined();
    expect(screen.getByTestId('outliner-help').textContent).toContain('Double-click to rename');
    expect(screen.getByText('C00')).toBeDefined();
    expect(screen.queryByText('C00 (Line)')).toBeNull();
    expect(screen.getByTestId('outliner-mode-line')).toBeDefined();
    expect(screen.getByTestId('outliner-mode-fill')).toBeDefined();
    expect(screen.getByText('Logo Group')).toBeDefined();
    expect(screen.queryByText('Grouped Circle')).toBeNull();

    fireEvent.click(screen.getByLabelText('Expand group'));
    expect(screen.getByText('Grouped Circle')).toBeDefined();
  });

  it('keeps canvas selection synchronized from object rows', () => {
    const selectObjects = vi.fn();
    const selectLayer = vi.fn();
    useProjectStore.setState({
      project: makeOutlinerProject(),
      selectedLayerId: 'black',
      selectedObjectIds: [],
      selectObjects,
      selectLayer,
    });

    render(<OutlinerPanel />);
    fireEvent.click(screen.getByTestId('outliner-object-loose'));

    expect(selectLayer).toHaveBeenCalledWith('black');
    expect(selectObjects).toHaveBeenCalledWith(['loose']);
  });

  it('renames layers and groups inline', async () => {
    const updateLayer = vi.fn().mockResolvedValue(true);
    const updateObject = vi.fn().mockResolvedValue(true);
    useUiStore.setState({ workspaceMode: 'design' });
    useProjectStore.setState({
      project: makeOutlinerProject(),
      selectedLayerId: 'black',
      selectedObjectIds: [],
      updateLayer,
      updateObject,
    });

    render(<OutlinerPanel />);

    fireEvent.doubleClick(screen.getByText('C00'));
    const layerInput = screen.getByTestId('outliner-layer-rename-input');
    expect((layerInput as HTMLInputElement).value).toBe('C00');
    fireEvent.change(layerInput, { target: { value: 'Engrave' } });
    fireEvent.keyDown(layerInput, { key: 'Enter' });
    await waitFor(() => expect(updateLayer).toHaveBeenCalledWith('black', { name: 'Engrave' }));

    fireEvent.doubleClick(screen.getByText('Logo Group'));
    const groupInput = screen.getByTestId('outliner-object-rename-input');
    fireEvent.change(groupInput, { target: { value: 'Clock Face' } });
    fireEvent.blur(groupInput);
    await waitFor(() => expect(updateObject).toHaveBeenCalledWith('group', { name: 'Clock Face' }));
  });

  it('drops an object onto another layer in one outliner move', async () => {
    const moveObjectsInOutliner = vi.fn().mockResolvedValue(true);
    useUiStore.setState({ workspaceMode: 'design' });
    useProjectStore.setState({
      project: makeOutlinerProject(),
      selectedLayerId: 'black',
      selectedObjectIds: [],
      moveObjectsInOutliner,
    });
    render(<OutlinerPanel />);
    const dataTransfer = { effectAllowed: '', dropEffect: '', setData: vi.fn() };

    await act(async () => {
      fireEvent.dragStart(screen.getByTestId('outliner-object-loose'), { dataTransfer });
    });
    expect(dataTransfer.setData).toHaveBeenCalled();
    await act(async () => {
      fireEvent.dragOver(screen.getByTestId('outliner-layer-red'), { dataTransfer });
    });
    await act(async () => {
      fireEvent.drop(screen.getByTestId('outliner-layer-red'), { dataTransfer });
    });

    expect(moveObjectsInOutliner).toHaveBeenCalledWith(['loose'], 'red', 'target');
  });

  it.each(['layer-image', 'object-photo'])('rejects vector drops on %s before submitting a move', (target) => {
    const drag = setupContentDrag();
    drag.start('object-loose');
    drag.over('object-target');
    expect(drag.dataTransfer.dropEffect).toBe('move');
    expect(drag.over(target)).toBe(true); // A native drop is enabled only by cancelling dragover.
    expect(drag.dataTransfer.dropEffect).toBe('none');
    expect(screen.getByRole('status').textContent).toContain('Image layers only accept images');
    drag.drop(target); // Also guard a drop dispatched directly by a webview.
    expect(drag.move).not.toHaveBeenCalled();
    expect(screen.queryByRole('status')).toBeNull();
  });

  it('lets a group of raster clones continue dragging from a blocked row to a valid row', () => {
    const drag = setupContentDrag();
    drag.start('object-images');
    drag.over('object-target');
    expect(screen.getByRole('status').textContent).toContain('Move images to an Image layer');
    drag.over('object-photo');
    expect(screen.queryByRole('status')).toBeNull();
    expect(drag.dataTransfer.dropEffect).toBe('move');
    drag.drop('object-photo');
    expect(drag.move).toHaveBeenCalledWith(['images'], 'image', null);
  });

  it('keeps a mixed selection together and allows moving it to a tool layer', () => {
    const drag = setupContentDrag(['loose', 'photo']);
    drag.start('object-photo');
    drag.over('layer-black');
    expect(screen.getByRole('status').textContent).toContain('separately');
    drag.drop('layer-black');
    expect(drag.move).not.toHaveBeenCalled();
    drag.start('object-photo');
    drag.over('layer-image');
    expect(drag.dataTransfer.dropEffect).toBe('none');
    drag.over('layer-tool');
    expect(drag.dataTransfer.dropEffect).toBe('move');
    drag.drop('layer-tool');
    expect(drag.move).toHaveBeenCalledWith(['loose', 'photo'], 'tool', null);
  });

  it('reorders processing layers by dragging a layer row', async () => {
    const reorderLayer = vi.fn().mockResolvedValue(undefined);
    useUiStore.setState({ workspaceMode: 'design' });
    useProjectStore.setState({
      project: makeOutlinerProject(),
      selectedLayerId: 'black',
      selectedObjectIds: [],
      reorderLayer,
    });
    render(<OutlinerPanel />);
    const dataTransfer = { effectAllowed: '', dropEffect: '', setData: vi.fn() };
    const target = screen.getByTestId('outliner-layer-red');

    await act(async () => {
      fireEvent.dragStart(screen.getByTestId('outliner-layer-black'), { dataTransfer });
    });
    await act(async () => {
      fireEvent.dragOver(target, { dataTransfer });
      fireEvent.drop(target, { dataTransfer });
    });

    expect(reorderLayer).toHaveBeenCalledWith('black', 1);
  });

  it('derives stable layer and object drop positions', () => {
    const project = makeOutlinerProject();
    expect(resolveLayerDropIndex(project.layers, 'black', 'red', 'after')).toBe(1);
    expect(resolveLayerDropIndex(project.layers, 'red', 'black', 'before')).toBe(0);
    expect(resolveObjectDropBeforeId(project, ['loose'], 'group', 'after')).toBeNull();
    expect(topLevelObjectsForLayer(project, 'black').map((object) => object.id)).toEqual(['group', 'loose']);
  });
});

describe('OutlinerPanel controls and look (stage 3)', () => {
  function setup(mode: 'design' | 'run' = 'design', overrides: Partial<ReturnType<typeof useProjectStore.getState>> = {}) {
    const actions = {
      selectObjects: vi.fn(),
      selectLayer: vi.fn(),
      updateLayer: vi.fn().mockResolvedValue(true),
      updateObject: vi.fn().mockResolvedValue(true),
      lockObjects: vi.fn().mockResolvedValue(true),
      unlockObjects: vi.fn().mockResolvedValue(true),
    };
    useUiStore.setState({ workspaceMode: mode });
    useProjectStore.setState({
      project: makeOutlinerProject(),
      selectedLayerId: 'black',
      selectedObjectIds: ['loose'],
      ...actions,
      ...overrides,
    });
    render(<OutlinerPanel />);
    return actions;
  }

  it('selects a row, and the selected row uses the soft accent tint of both themes', () => {
    const actions = setup();
    const row = screen.getByTestId('outliner-object-loose');
    expect(row).toHaveAttribute('aria-selected', 'true');
    expect(row.className).toContain('bg-bb-accent/[0.14]');
    expect(row.className).toContain("[html[data-theme='light']_&]:bg-bb-accent/10");
    expect(row.className).toContain('h-[26px]');
    expect(row.className).toContain('rounded-[6px]');
    expect(row.className).not.toMatch(/focus(-visible)?:ring/);
    expect(row.style.paddingLeft).toBe('30px');
    fireEvent.click(screen.getByTestId('outliner-object-group'));
    expect(actions.selectLayer).toHaveBeenCalledWith('black');
    expect(actions.selectObjects).toHaveBeenCalledWith(['group']);
  });

  it('expands and collapses a layer and a group with named chevrons', () => {
    setup();
    fireEvent.click(screen.getByRole('button', { name: 'Expand group' }));
    expect(screen.getByTestId('outliner-object-group')).toHaveAttribute('aria-expanded', 'true');
    expect(screen.getByTestId('outliner-object-child').style.paddingLeft).toBe('52px');
    const layerRow = screen.getByTestId('outliner-layer-black');
    fireEvent.click(within(layerRow).getByRole('button', { name: 'Collapse layer' }));
    expect(layerRow).toHaveAttribute('aria-expanded', 'false');
    expect(screen.queryByTestId('outliner-object-loose')).toBeNull();
  });

  it('hides and shows a layer or object with a named, pressed toggle that does not select the row', () => {
    const actions = setup();
    const hideLayer = screen.getByRole('button', { name: 'Hide C00' });
    expect(hideLayer).not.toHaveAttribute('aria-pressed');
    fireEvent.click(hideLayer);
    expect(actions.updateLayer).toHaveBeenCalledWith('black', { visible: false });
    expect(actions.selectLayer).not.toHaveBeenCalled();
    const hideObject = screen.getByRole('button', { name: 'Hide Logo Group' });
    expect(hideObject).not.toHaveAttribute('aria-pressed');
    fireEvent.click(hideObject);
    expect(actions.updateObject).toHaveBeenCalledWith('group', { visible: false });
    expect(actions.selectObjects).not.toHaveBeenCalled();
  });

  it('names a hidden object "Show {name}" with the active look and no aria-pressed', () => {
    const project = makeOutlinerProject();
    project.objects = project.objects.map((o) => (o.id === 'loose' ? { ...o, visible: false } : o));
    project.layers = project.layers.map((l) => (l.id === 'red' ? { ...l, visible: false } : l));
    const actions = setup('design', { project });
    const show = screen.getByRole('button', { name: 'Show Loose Rectangle' });
    expect(show).not.toHaveAttribute('aria-pressed');
    expect(show.className).toContain('text-bb-accent');
    fireEvent.click(show);
    expect(actions.updateObject).toHaveBeenCalledWith('loose', { visible: true });
    expect(screen.getByRole('button', { name: 'Show Red Fill' })).not.toHaveAttribute('aria-pressed');
  });

  it('locks an object and its descendants, and unlocks a locked one', () => {
    const project = makeOutlinerProject();
    project.objects = project.objects.map((o) => (o.id === 'target' ? { ...o, locked: true } : o));
    const actions = setup('design', { project });
    const lock = screen.getByRole('button', { name: 'Lock Logo Group' });
    expect(lock).not.toHaveAttribute('aria-pressed');
    fireEvent.click(lock);
    expect(actions.lockObjects).toHaveBeenCalledWith(['group', 'child']);
    const unlock = screen.getByRole('button', { name: 'Unlock Red Circle' });
    expect(unlock).not.toHaveAttribute('aria-pressed');
    expect(unlock.className).toContain('text-bb-accent');
    fireEvent.click(unlock);
    expect(actions.unlockObjects).toHaveBeenCalledWith(['target']);
    expect(actions.selectObjects).not.toHaveBeenCalled();
  });

  it('Enter on a focused eye toggle reaches the toggle, not the row', () => {
    const actions = setup();
    const hide = screen.getByRole('button', { name: 'Hide Logo Group' });
    const notCancelled = fireEvent.keyDown(hide, { key: 'Enter' });
    expect(notCancelled).toBe(true);
    expect(actions.selectObjects).not.toHaveBeenCalled();
    fireEvent.keyDown(screen.getByTestId('outliner-object-group'), { key: 'Enter' });
    expect(actions.selectObjects).toHaveBeenCalledWith(['group']);
  });

  it('the tree keeps top padding so the first row focus outline is not clipped', () => {
    setup();
    const tree = screen.getByRole('tree', { name: 'Outliner' });
    expect(tree.className).toContain('pt-1');
    expect(tree.className).toContain('pb-1.5');
  });

  it('draws the layer colour mark with the shared ColorDot square (9 px, 3 px radius)', () => {
    setup();
    const mark = screen.getByTestId('outliner-layer-black').querySelector('[data-color-dot]') as HTMLElement;
    expect(mark).not.toBeNull();
    expect(mark.className).toContain('rounded-[3px]');
    expect(mark.style.width).toBe('9px');
    expect(mark.style.backgroundColor).toBe('rgb(0, 0, 0)');
  });

  it('F2 starts a rename from the focused row', () => {
    setup();
    fireEvent.keyDown(screen.getByTestId('outliner-object-loose'), { key: 'F2' });
    expect(screen.getByTestId('outliner-object-rename-input')).toHaveValue('Loose Rectangle');
  });

  it('shows the summary as a sentence-case heading with the help hint below', () => {
    setup();
    const heading = screen.getByRole('heading', { name: '2 layers · 4 objects' });
    expect(heading.className).not.toMatch(/uppercase|tracking-\[/);
    expect(heading.className).toContain('text-label');
    expect(screen.getByTestId('outliner-help').className).toContain('text-hint');
  });

  it('read-only in Run mode: no grips, rename, eye, lock or drag', () => {
    setup('run');
    expect(screen.queryByTestId('outliner-help')).toBeNull();
    expect(screen.queryByRole('button', { name: /^Hide |^Show |^Lock |^Unlock / })).toBeNull();
    expect(screen.getByTestId('outliner-layer-black')).toHaveAttribute('draggable', 'false');
    expect(screen.getByTestId('outliner-object-loose')).toHaveAttribute('draggable', 'false');
    fireEvent.doubleClick(screen.getByText('Loose Rectangle'));
    fireEvent.keyDown(screen.getByTestId('outliner-object-loose'), { key: 'F2' });
    expect(screen.queryByTestId('outliner-object-rename-input')).toBeNull();
    expect(screen.getByRole('button', { name: 'Expand group' })).toBeInTheDocument();
  });

  it('shows "No project" through the shared empty state', () => {
    useProjectStore.setState({ project: null });
    render(<OutlinerPanel />);
    expect(screen.getByText('No project').tagName).toBe('STRONG');
  });

  it('draws the drop line in the accent colour', async () => {
    useUiStore.setState({ workspaceMode: 'design' });
    useProjectStore.setState({ project: makeOutlinerProject(), selectedLayerId: 'black', selectedObjectIds: [] });
    render(<OutlinerPanel />);
    const dataTransfer = { effectAllowed: '', dropEffect: '', setData: vi.fn() };
    const target = screen.getByTestId('outliner-layer-red');
    target.getBoundingClientRect = () => ({ top: 0, height: 26, bottom: 26, left: 0, right: 100, width: 100, x: 0, y: 0, toJSON: () => ({}) });
    await act(async () => { fireEvent.dragStart(screen.getByTestId('outliner-layer-black'), { dataTransfer }); });
    await act(async () => { fireEvent.dragOver(target, { dataTransfer, clientY: 20 }); });
    const line = target.querySelector('[data-outliner-drop-line]');
    expect(line).not.toBeNull();
    expect(line!.className).toContain('bg-bb-accent');
    expect(line!.className).toContain('bottom-0');
  });
});
