import { describe, it, expect, vi, afterEach } from 'vitest';
import '@testing-library/jest-dom/vitest';
import { act, render, screen, cleanup, fireEvent } from '@testing-library/react';
import { LayerList } from '../LayerList';
import { INSPECTOR_TITLE_BAR_CLASS } from '../../shared/panelAppearance';
import { useProjectStore } from '../../../stores/projectStore';
import { useUiStore } from '../../../stores/uiStore';
import { makeLayer, makeProject, makeProjectObject } from '../../../test-utils/projectFixtures';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null) }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));

const initialProject = useProjectStore.getState();
const initialUi = useUiStore.getState();
afterEach(() => {
  cleanup();
  useProjectStore.setState(initialProject, true);
  useUiStore.setState(initialUi, true);
});

const setup = () => {
  const layer = makeLayer({ id: 'l1', name: 'Cut', operation: 'line', color_tag: '#FF0000' });
  const obj = makeProjectObject({
    id: 'o1', name: 'R', layer_id: 'l1',
    data: { type: 'shape', kind: 'rectangle', width: 10, height: 10, corner_radius: 0 },
  });
  return { layer, obj };
};

describe('layer card action buttons', () => {
  it('keeps the layer actions together in the card header', () => {
    const { layer, obj } = setup();
    useProjectStore.setState({ project: makeProject({ layers: [layer], objects: [obj] }) });
    render(<LayerList />);

    const headerActions = screen.getByTestId('layer-header-actions');
    expect(headerActions.contains(screen.getByTestId('select-all-on-layer'))).toBe(true);
    expect(headerActions.contains(screen.getByTestId('lock-layer'))).toBe(true);
    expect(headerActions.contains(screen.getByTestId('copy-layer-settings'))).toBe(true);
    expect(headerActions.contains(screen.getByTestId('paste-layer-settings'))).toBe(true);
    expect(headerActions.contains(screen.getByTestId('layer-move-earlier'))).toBe(true);
    expect(headerActions.contains(screen.getByTestId('layer-move-later'))).toBe(true);
    expect(headerActions.contains(screen.getByTestId('delete-layer'))).toBe(true);
  });

  it('uses the shared inspector title treatment', () => {
    const { layer, obj } = setup();
    useProjectStore.setState({ project: makeProject({ layers: [layer], objects: [obj] }) });
    render(<LayerList />);

    const titleBar = screen.getByTestId('layer-title-bar');
    expect(titleBar.className).toBe(INSPECTOR_TITLE_BAR_CLASS);
  });

  it('select-all selects the layer objects', () => {
    const { layer, obj } = setup();
    const selectObjects = vi.fn();
    useProjectStore.setState({ project: makeProject({ layers: [layer], objects: [obj] }), selectObjects });
    render(<LayerList />);
    fireEvent.click(screen.getByTestId('select-all-on-layer'));
    expect(selectObjects).toHaveBeenCalledWith(['o1']);
  });

  it('lock button locks unlocked layer objects', () => {
    const { layer, obj } = setup();
    const lockObjects = vi.fn();
    useProjectStore.setState({ project: makeProject({ layers: [layer], objects: [obj] }), lockObjects });
    render(<LayerList />);
    fireEvent.click(screen.getByTestId('lock-layer'));
    expect(lockObjects).toHaveBeenCalledWith(['o1']);
  });

  it('select-all and lock are disabled on an empty layer', () => {
    const { layer } = setup();
    useProjectStore.setState({ project: makeProject({ layers: [layer], objects: [] }) });
    render(<LayerList />);
    expect((screen.getByTestId('select-all-on-layer') as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByTestId('lock-layer') as HTMLButtonElement).disabled).toBe(true);
  });

  it('copy stores settings and paste applies them', () => {
    const { layer, obj } = setup();
    const copyLayerSettings = vi.fn();
    const pasteLayerSettings = vi.fn();
    useProjectStore.setState({
      project: makeProject({ layers: [layer], objects: [obj] }),
      copyLayerSettings,
      pasteLayerSettings,
    });
    useUiStore.setState({ layerSettingsClipboard: [{ operation: 'line' }] as never });
    render(<LayerList />);
    fireEvent.click(screen.getByTestId('copy-layer-settings'));
    expect(copyLayerSettings).toHaveBeenCalledWith('l1');
    fireEvent.click(screen.getByTestId('paste-layer-settings'));
    expect(pasteLayerSettings).toHaveBeenCalledWith('l1');
  });

  it('names every header action and keeps the lock state as aria-pressed', () => {
    const { layer, obj } = setup();
    useProjectStore.setState({ project: makeProject({ layers: [layer], objects: [{ ...obj, locked: true }] }) });
    render(<LayerList />);
    const named: [string, string][] = [
      ['select-all-on-layer', 'Select all objects on this layer'],
      ['lock-layer', 'Toggle lock on layer objects'],
      ['copy-layer-settings', 'Copy layer settings'],
      ['paste-layer-settings', 'No layer settings on clipboard'],
      ['layer-move-earlier', 'Move up'],
      ['layer-move-later', 'Move down'],
      ['delete-layer', 'Delete layer'],
    ];
    for (const [id, name] of named) expect(screen.getByRole('button', { name })).toBe(screen.getByTestId(id));
    expect(screen.getByTestId('lock-layer')).toHaveAttribute('aria-pressed', 'true');
    // Delete is a quiet secondary, never red.
    expect(screen.getByTestId('delete-layer').className).not.toMatch(/error/);
  });

  it('run-order buttons move the layer one step and disable at the ends', () => {
    const first = makeLayer({ id: 'l1', name: 'A', operation: 'line', color_tag: '#FF0000' });
    const middle = makeLayer({ id: 'l2', name: 'B', operation: 'line', color_tag: '#00FF00' });
    const last = makeLayer({ id: 'l3', name: 'C', operation: 'line', color_tag: '#0000FF' });
    const reorderLayer = vi.fn();
    useProjectStore.setState({ project: makeProject({ layers: [first, middle, last], objects: [] }), selectedLayerId: 'l2', reorderLayer });
    const { rerender } = render(<LayerList />);
    fireEvent.click(screen.getByTestId('layer-move-earlier'));
    expect(reorderLayer).toHaveBeenLastCalledWith('l2', 0);
    fireEvent.click(screen.getByTestId('layer-move-later'));
    expect(reorderLayer).toHaveBeenLastCalledWith('l2', 2);

    act(() => useProjectStore.setState({ selectedLayerId: 'l1' }));
    rerender(<LayerList />);
    expect(screen.getByTestId('layer-move-earlier')).toBeDisabled();
    expect(screen.getByTestId('layer-move-later')).toBeEnabled();
    fireEvent.click(screen.getByTestId('layer-move-earlier'));
    expect(reorderLayer).toHaveBeenCalledTimes(2);

    act(() => useProjectStore.setState({ selectedLayerId: 'l3' }));
    rerender(<LayerList />);
    expect(screen.getByTestId('layer-move-earlier')).toBeEnabled();
    expect(screen.getByTestId('layer-move-later')).toBeDisabled();
  });

  it('delete layer calls removeLayer', () => {
    const { layer, obj } = setup();
    const removeLayer = vi.fn();
    useProjectStore.setState({ project: makeProject({ layers: [layer], objects: [obj] }), removeLayer });
    render(<LayerList />);
    fireEvent.click(screen.getByTestId('delete-layer'));
    expect(removeLayer).toHaveBeenCalledWith('l1');
  });
});
