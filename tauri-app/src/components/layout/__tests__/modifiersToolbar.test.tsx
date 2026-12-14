import '@testing-library/jest-dom/vitest';
import { describe, it, expect, vi, afterEach } from 'vitest';
import { render, screen, cleanup, fireEvent, waitFor } from '@testing-library/react';
import { ModifiersToolbar } from '../ModifiersToolbar';
import { useProjectStore } from '../../../stores/projectStore';
import { useUiStore } from '../../../stores/uiStore';
import { makeLayer, makeProject as makeProjectFixture, makeProjectObject, makeTextObjectData } from '../../../test-utils/projectFixtures';
import { clearPendingEdit, setPendingEdit, updatePendingContent } from '../../../canvas/textEditSession';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null) }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));

const makeProject = (locked = false) => ({
  ...makeProjectFixture({
    metadata: { format_version: '1', app_version: '0.1.0', project_id: 'p1', project_name: 'Test', created_at: '', modified_at: '' },
    layers: [makeLayer({ id: 'l1', name: 'L1', operation: 'line', color_tag: '#ff0000' })],
    assets: [],
  }),
  objects: [
    makeProjectObject({ id: 'a', name: 'A', locked, layer_id: 'l1', data: { type: 'shape' as const, kind: 'rectangle' as const, width: 10, height: 10, corner_radius: 0 } }),
    makeProjectObject({ id: 'b', name: 'B', locked, transform: { a: 1, b: 0, c: 0, d: 1, tx: 20, ty: 0 }, bounds: { min: { x: 20, y: 0 }, max: { x: 30, y: 10 } }, layer_id: 'l1', z_index: 1, data: { type: 'shape' as const, kind: 'rectangle' as const, width: 10, height: 10, corner_radius: 0 }, created_at: '2026-01-01T00:00:01Z' }),
  ],
});

const initialState = useProjectStore.getState();
const initialUiState = useUiStore.getState();

afterEach(() => {
  cleanup();
  clearPendingEdit();
  useProjectStore.setState(initialState, true);
  useUiStore.setState(initialUiState, true);
});

describe('ModifiersToolbar', () => {
  it('renders all modifier buttons', () => {
    render(<ModifiersToolbar />);
    expect(screen.getByRole('button', { name: 'Offset' })).toBeDefined();
    expect(screen.getByRole('button', { name: 'Grid Array' })).toBeDefined();
    expect(screen.getByRole('button', { name: 'Circular Array' })).toBeDefined();
    expect(screen.getByRole('button', { name: 'Set Start Point' })).toBeDefined();
    expect(screen.getByRole('button', { name: 'Radius Tool' })).toBeDefined();
  });

  it('does not duplicate Boolean operations from the Properties panel', () => {
    render(<ModifiersToolbar />);
    expect(screen.queryByRole('button', { name: 'Weld' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Union' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Subtract' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Intersect' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Exclude' })).toBeNull();
  });

  it('all buttons disabled when selected objects are locked', () => {
    useProjectStore.setState({ project: makeProject(true), selectedObjectIds: ['a', 'b'] });
    render(<ModifiersToolbar />);
    expect(screen.getByRole('button', { name: 'Offset' }).closest('button')?.disabled).toBe(true);
    expect(screen.getByRole('button', { name: 'Grid Array' }).closest('button')?.disabled).toBe(true);
    expect(screen.getByRole('button', { name: 'Circular Array' }).closest('button')?.disabled).toBe(true);
  });

  it('Grid Array button opens a contextual Properties session instead of a dialog', () => {
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['a', 'b'] });
    render(<ModifiersToolbar />);
    fireEvent.click(screen.getByRole('button', { name: 'Grid Array' }));
    expect(useUiStore.getState().modifierPropertiesSession).toEqual({
      kind: 'grid_array',
      objectIds: ['a', 'b'],
    });
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(screen.getByRole('button', { name: 'Grid Array' })).toHaveAttribute('aria-pressed', 'true');
    expect(screen.getByRole('button', { name: 'Offset' })).toHaveAttribute('aria-pressed', 'false');
  });

  it('Circular Array button opens a contextual Properties session instead of a dialog', () => {
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['a', 'b'] });
    render(<ModifiersToolbar />);
    fireEvent.click(screen.getByRole('button', { name: 'Circular Array' }));
    expect(useUiStore.getState().modifierPropertiesSession).toEqual({
      kind: 'circular_array',
      objectIds: ['a', 'b'],
    });
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it('opens a modifier session after an active inline text edit finishes committing', async () => {
    const project = makeProject();
    project.objects[0] = { ...project.objects[0], data: makeTextObjectData({ content: 'Hello' }) };
    let finishCommit!: (saved: boolean) => void;
    const updateObjectData = vi.fn().mockReturnValue(new Promise<boolean>((resolve) => {
      finishCommit = resolve;
    }));
    useProjectStore.setState({ project, selectedObjectIds: ['a'], updateObjectData });
    useUiStore.setState({ textEditObjectId: 'a', textEditMode: 'double-click' });
    setPendingEdit('a', 'Hello');
    updatePendingContent('Hello edited');

    render(<ModifiersToolbar />);
    fireEvent.click(screen.getByRole('button', { name: 'Offset' }));
    expect(useUiStore.getState().modifierPropertiesSession).toBeNull();

    finishCommit(true);
    await waitFor(() => {
      expect(useUiStore.getState().modifierPropertiesSession).toEqual({
        kind: 'offset',
        objectIds: ['a'],
      });
    });
  });

  it('clicking an active modifier button closes its Properties session', () => {
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['a', 'b'] });
    useUiStore.setState({ modifierPropertiesSession: { kind: 'offset', objectIds: ['a', 'b'] } });
    render(<ModifiersToolbar />);

    fireEvent.click(screen.getByRole('button', { name: 'Offset' }));

    expect(useUiStore.getState().modifierPropertiesSession).toBeNull();
  });

  it('Grid Array button does not open dialog when locked', () => {
    const gridArray = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project: makeProject(true), selectedObjectIds: ['a', 'b'], gridArray });
    render(<ModifiersToolbar />);
    fireEvent.click(screen.getByRole('button', { name: 'Grid Array' }));
    expect(useUiStore.getState().modifierPropertiesSession).toBeNull();
    expect(gridArray).not.toHaveBeenCalled();
  });

  describe('gates per selection', () => {
    const NAMES = ['Offset', 'Grid Array', 'Circular Array', 'Set Start Point', 'Radius Tool'];
    const enabled = () => NAMES.filter((name) => !(screen.getByRole('button', { name }) as HTMLButtonElement).disabled);

    it('nothing selected: every modifier disabled, each naming itself through title', () => {
      useProjectStore.setState({ project: makeProject(), selectedObjectIds: [] });
      render(<ModifiersToolbar />);
      expect(enabled()).toEqual([]);
      for (const name of NAMES) expect(screen.getByRole('button', { name })).toHaveAttribute('title', name);
    });

    it('one rectangle: every modifier enabled, none with a native title', () => {
      useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['a'] });
      render(<ModifiersToolbar />);
      expect(enabled()).toEqual(NAMES);
      for (const name of NAMES) expect(screen.getByRole('button', { name })).not.toHaveAttribute('title');
    });

    it('several objects: Set Start Point and Radius Tool need one vector', () => {
      useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['a', 'b'] });
      render(<ModifiersToolbar />);
      expect(enabled()).toEqual(['Offset', 'Grid Array', 'Circular Array']);
    });

    it('one open path: every modifier enabled', () => {
      const project = makeProject();
      project.objects[0] = { ...project.objects[0], data: { type: 'vector_path', path_data: 'M0 0 L10 10', closed: false } };
      useProjectStore.setState({ project, selectedObjectIds: ['a'] });
      render(<ModifiersToolbar />);
      expect(enabled()).toEqual(NAMES);
    });

    it('Radius Tool is pressed while armed, and Set Start Point is an action without aria-pressed', () => {
      useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['a'] });
      useUiStore.setState({ activeTool: 'radius' });
      render(<ModifiersToolbar />);
      expect(screen.getByRole('button', { name: 'Radius Tool' })).toHaveAttribute('aria-pressed', 'true');
      expect(screen.getByRole('button', { name: 'Set Start Point' })).not.toHaveAttribute('aria-pressed');
    });

    it('modifier icons are 20 px two-tone glyphs, drawn in the disabled colour when disabled', () => {
      render(<ModifiersToolbar />);
      for (const name of NAMES) {
        const btn = screen.getByRole('button', { name });
        const svg = btn.querySelector('svg');
        expect(svg?.getAttribute('width'), name).toBe('20');
        expect(svg?.querySelector('[opacity="0.2"]'), name).not.toBeNull();
        expect(btn, name).toHaveClass('text-bb-text-disabled');
      }
    });
  });
});
