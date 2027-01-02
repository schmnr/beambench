import { runWorkspaceTool } from './agentTools';
import { afterEach, describe, expect, it } from 'vitest';
import { APP_COMMANDS as C } from './appCommandIds';
import { applyWorkspaceAction, trackWorkspaceRefresh } from './agentWorkspace';
import { useProjectStore } from '../stores/projectStore';
import { useUndoStore } from '../stores/undoStore';
import { useUnsavedGuardStore } from '../stores/unsavedGuardStore';
import { useUiStore } from '../stores/uiStore';
import { makeProject, makeProjectObject } from '../test-utils/projectFixtures';
import { clearClipboard } from '../utils/clipboard';

const undoState = useUndoStore.getState();
const projectState = useProjectStore.getState();
const uiState = useUiStore.getState();
afterEach(() => {
  clearClipboard();
  useUndoStore.setState(undoState, true);
  useUnsavedGuardStore.getState().clear();
  useProjectStore.setState(projectState, true);
  useUiStore.setState(uiState, true);
});

describe('agent workspace', () => {
  it('reports non-modal array controls with their selected objects', async () => {
    useUiStore.setState({ modifierPropertiesSession: { kind: 'circular_array', objectIds: ['box'] } });
    const state = await applyWorkspaceAction({ kind: 'state' });
    expect(state.dialog).toBeNull();
    expect(state.modifier_properties).toEqual({ kind: 'circular_array', object_ids: ['box'], workflow: 'circular_array' });
    useUiStore.getState().closeModifierProperties();
    expect((await applyWorkspaceAction({ kind: 'state' })).modifier_properties).toBeNull();
  });

  it('reports refresh separately and acknowledges only the last painted design transaction', async () => {
    const project = makeProject();
    useProjectStore.setState({ project });
    let finish!: () => void;
    const first = trackWorkspaceRefresh(new Promise<void>(resolve => { finish = resolve; }), 'older');
    const pending = await applyWorkspaceAction({ kind: 'state' });
    expect(pending.busy_reason).toBe('refresh');
    expect(pending.retry_after_ms).toBeGreaterThan(0);
    await trackWorkspaceRefresh(Promise.resolve(), 'latest');
    finish();
    await first;
    const settled = await applyWorkspaceAction({ kind: 'state' });
    expect(settled.busy).toBe(false);
    expect(settled.last_rendered_transaction_id).toBe('latest');
    useProjectStore.setState({ project: null });
    expect((await applyWorkspaceAction({ kind: 'state' })).last_rendered_transaction_id).toBeNull();
  });

  it('reads back selection, rejects stale IDs and copies the requested artwork', async () => {
    const project = makeProject({ objects: [makeProjectObject({ id: 'a' }), makeProjectObject({ id: 'b' })] });
    useProjectStore.setState({ project });
    const project_id = project.metadata.project_id;
    const selected = await applyWorkspaceAction({ kind: 'select', project_id, object_ids: ['a'] });
    expect(selected.selected_ids).toEqual(['a']);
    await expect(applyWorkspaceAction({ kind: 'select', project_id, object_ids: ['a', 'missing'] })).rejects.toThrow('Unknown object');
    await expect(applyWorkspaceAction({ kind: 'select', project_id: 'different', object_ids: [] })).rejects.toThrow('Project changed');
    await expect(applyWorkspaceAction({ kind: 'action', project_id, selected_ids: ['b'], action: 'edit.cut' })).rejects.toThrow('Selection changed');
    const copy = await applyWorkspaceAction({ kind: 'action', project_id, selected_ids: ['a'], action: 'edit.copy' });
    expect(copy.has_clipboard).toBe(true);
    expect(copy.selected_ids).toEqual(['a']);
    expect(copy.object_count).toBe(2);
  });

  it('waits for history changes and leaves the unsaved prompt available to the agent', async () => {
    const project = makeProject({ dirty: true });
    useProjectStore.setState({ project });
    const project_id = project.metadata.project_id;
    const request = { kind: 'action' as const, project_id, selected_ids: [] };
    useUndoStore.setState({
      canUndo: true,
      undo: async () => {
        await new Promise(resolve => setTimeout(resolve, 1));
        useProjectStore.setState({ project: { ...project, objects: [makeProjectObject({ id: 'restored' })] } });
      },
    });
    const state = await applyWorkspaceAction({ ...request, action: C.EDIT_UNDO });
    expect(state.object_count).toBe(1);
    await applyWorkspaceAction({ ...request, action: C.FILE_OPEN });
    expect(useUnsavedGuardStore.getState().pendingAction).toBeTruthy();
    expect(useProjectStore.getState().project?.dirty).toBe(true);
  });

  it('reports missing selection requirements before accepting an edit', async () => {
    const project = makeProject({ objects: [] });
    useProjectStore.setState({ project, selectedObjectIds: [] });
    const state = await applyWorkspaceAction({ kind: 'state' });
    for (const action of [C.ARRANGE_MAKE_SAME_WIDTH, C.ARRANGE_MAKE_SAME_HEIGHT,
      C.ARRANGE_DISTRIBUTE_HORIZONTAL, C.ARRANGE_DISTRIBUTE_VERTICAL, C.FILE_SAVE_PROCESSED_BITMAP]) {
      expect(state.actions.find(a => a.id === action)?.enabled).toBe(false);
      await expect(applyWorkspaceAction({ kind: 'action', action, selected_ids: [], project_id: state.project_id })).rejects.toThrow('disabled');
    }
  });

  it('applies absolute view settings idempotently and reports actual state', async () => {
    const project = makeProject();
    useProjectStore.setState({ project });
    const flash_layer = project.layers[0].id;
    const view = { kind: 'view', show_last_position: true, measured_area: false, flash_layer, zoom: 116, offset: [10, 12], grid: false, snap_to_grid: true, mode: 'run' } as const;
    for (let i = 0; i < 2; i++) {
      const state = await applyWorkspaceAction({ ...view, offset: [...view.offset] });
      expect(state).toMatchObject({ show_last_position: true, measured_area: false, flash_layer, zoom: 116, offset: [10, 12], grid: false, snap_to_grid: true, mode: 'run' });
    }
  });
});

describe('agent menu policy', () => {
  it('accounts for each registered menu command when the desktop grows', async () => {
    const { actions } = await applyWorkspaceAction({ kind: 'state' });
    const covered = new Set(actions.map(a => a.id));
    // Direct file and window commands, native workflows and absolute view settings.
    const direct = new Set([
      C.APP_QUIT, C.FILE_LASER_WINDOW, C.FILE_NEW, C.FILE_OPEN_RECENT, C.VIEW_CAPTURE_CAMERA, C.VIEW_TOGGLE_GRID,
      C.VIEW_TOGGLE_SNAP_TO_GRID, C.VIEW_TOGGLE_SNAP_TO_OBJECTS,
      // Positioning uses move_laser_to_project_point and machine jog with confirmation.
      C.TOOLS_POSITION_LASER, C.ARRANGE_JOG_LASER_LEFT, C.ARRANGE_JOG_LASER_RIGHT,
      C.ARRANGE_JOG_LASER_UP, C.ARRANGE_JOG_LASER_DOWN, C.ARRANGE_MOVE_LASER_TO_SELECTION_CENTER,
      C.ARRANGE_MOVE_LASER_TO_SELECTION_UPPER_LEFT, C.ARRANGE_MOVE_LASER_TO_SELECTION_UPPER_RIGHT,
      C.ARRANGE_MOVE_LASER_TO_SELECTION_LOWER_LEFT, C.ARRANGE_MOVE_LASER_TO_SELECTION_LOWER_RIGHT,
      C.ARRANGE_MOVE_LASER_TO_SELECTION_TOP, C.ARRANGE_MOVE_LASER_TO_SELECTION_BOTTOM,
      C.ARRANGE_MOVE_LASER_TO_SELECTION_LEFT, C.ARRANGE_MOVE_LASER_TO_SELECTION_RIGHT,
      // These commands are shelved in the desktop itself.
      C.FILE_PREFS_EDIT_HOTKEYS, C.ARRANGE_RUBBER_BAND_OUTLINE,
    ] as string[]);
    expect(Object.values(C).filter(id => !covered.has(id) && !direct.has(id))).toEqual([]);
  });

  it('never routes motion through the menu or pastes from the OS clipboard', async () => {
    const project = makeProject({ objects: [makeProjectObject({ id: 'a', locked: true })] });
    useProjectStore.setState({ project, selectedObjectIds: ['a'] });
    const { actions } = await applyWorkspaceAction({ kind: 'state' });
    expect(new Set(actions.map(a => a.id)).size).toBe(actions.length);
    expect(actions.some(a => /move_laser|jog_laser/.test(a.id))).toBe(false);
    for (const id of ['edit.cut', 'edit.paste', 'edit.paste_in_place']) {
      expect(actions.find(a => a.id === id)?.enabled, id).toBe(false);
    }
    expect(actions.find(a => a.id === 'machine.setup')?.enabled).toBe(true);
    expect(actions.find(a => a.id === 'file.print_black')?.enabled).toBe(true);
  });
});

describe('agent tools', () => {
  it('reads the same desktop measurement results without changing the selection', async () => {
    expect(await runWorkspaceTool({ kind: 'measure', mode: 'linear', points: [[1, 1], [4, 5]] })).toMatchObject({ lengthMm: 5 });
    expect(await runWorkspaceTool({ kind: 'measure', mode: 'angle', points: [[0, 0], [0, 1], [0, 0], [1, 0]] })).toMatchObject({ angleDeg: 90 });
    await expect(runWorkspaceTool({ kind: 'measure', mode: 'radius', object_ids: ['missing'] })).rejects.toThrow('Unknown object');
  });

  it('changes the actual jog and job defaults and rejects invalid fields', async () => {
    await runWorkspaceTool({ kind: 'preferences', jog_mm: 3, jog_feed: 450, job_options: { cut_selected_graphics: true } });
    expect(await runWorkspaceTool({ kind: 'preferences' })).toMatchObject({ jog_mm: 3, jog_feed: 450, job_options: { cut_selected_graphics: true } });
    await expect(runWorkspaceTool({ kind: 'preferences', jog_mm: -5 })).rejects.toThrow('positive');
    await expect(runWorkspaceTool({ kind: 'preferences', text_defaults: { unknown: true } as never })).rejects.toThrow('Unknown preference');
  });

  it('keeps position-laser gestures out of the general canvas input', async () => {
    const project = makeProject();
    useProjectStore.setState({ project });
    useUiStore.setState({ workspaceMode: 'design', activeTool: 'laser_position' });
    await expect(runWorkspaceTool({ kind: 'canvas', project_id: project.metadata.project_id, tool: 'laser_position', command: 'click', points: [[10, 10]] })).rejects.toThrow('artwork tool');
  });
});
