import '@testing-library/jest-dom/vitest';
import { describe, it, expect, vi, afterEach } from 'vitest';
import { render, screen, cleanup, fireEvent, act, within } from '@testing-library/react';
import { invoke } from '@tauri-apps/api/core';
import { TransformSection } from '../TransformSection';
import { useProjectStore } from '../../../stores/projectStore';
import { useAppStore } from '../../../stores/appStore';
import { useUiStore } from '../../../stores/uiStore';
import { useNotificationStore } from '../../../stores/notificationStore';
import { makeAppSettings, makeLayer, makeProject as makeProjectFixture, makeProjectObject, makeTransformLocks } from '../../../test-utils/projectFixtures';
import { clearCanvasViewportSize, setCanvasViewportSize } from '../../../canvas/canvasViewportRegistry';

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn((cmd: string) => {
    if (cmd === 'get_system_fonts') return Promise.resolve(['Arial', 'Helvetica', 'Times New Roman']);
    return Promise.resolve(null);
  }),
}));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));

const makeProject = () => ({
  ...makeProjectFixture({
    metadata: { format_version: '1', app_version: '0.1.0', project_id: 'p1', project_name: 'Test', created_at: '', modified_at: '' },
    layers: [makeLayer({ id: 'l1', name: 'L1', operation: 'line', color_tag: '#ff0000' })],
    assets: [],
  }),
  objects: [makeProjectObject({
    id: 'obj1', name: 'Rect1',
    bounds: { min: { x: 10, y: 20 }, max: { x: 60, y: 70 } },
    layer_id: 'l1',
    data: { type: 'shape' as const, kind: 'rectangle' as const, width: 50, height: 50, corner_radius: 0 },
  })],
});

const makeBottomLeftProject = () => {
  const project = makeProject();
  return {
    ...project,
    workspace: { ...project.workspace, bed_width_mm: 400, bed_height_mm: 300, origin: 'bottom_left' as const },
  };
};

// DOM order of spinbuttons:
// X/Y col: X(0), Y(1)  then W/H+Scale col: W(2), SX(3), H(4), SY(5)  then Rot(6)
const IDX_X = 0;
const IDX_Y = 1;
const IDX_W = 2;
const IDX_H = 3;
const IDX_SCALE_X = 4;
const IDX_SCALE_Y = 5;
const IDX_ROT = 6;

// Typed input buffers locally and commits on blur (or Enter).
const typeAndCommit = (input: Element, value: string) => {
  fireEvent.change(input, { target: { value } });
  fireEvent.blur(input);
};

const initialState = useProjectStore.getState();
const initialAppState = useAppStore.getState();
const initialUiState = useUiStore.getState();

afterEach(() => {
  cleanup();
  useProjectStore.setState(initialState, true);
  useAppStore.setState(initialAppState, true);
  useUiStore.setState(initialUiState, true);
  clearCanvasViewportSize();
});

describe('TransformSection — position/size', () => {
  it('renders X/Y/W/H fields when object selected', () => {
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'] });
    render(<TransformSection />);
    expect(screen.getByText('X')).toBeDefined();
    expect(screen.getByText('Y')).toBeDefined();
    expect(screen.getByText('W')).toBeDefined();
    expect(screen.getByText('H')).toBeDefined();
    expect(screen.getAllByRole('spinbutton').length).toBe(7);
  });

  it('heads the section with a plain sentence-case title and the header actions in one row', () => {
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'] });
    render(<TransformSection />);

    const titleBar = within(screen.getByTestId('transform-title-bar'));
    const title = titleBar.getByText('Transform');
    expect(title).toHaveClass('text-title');
    expect(title.className).not.toMatch(/uppercase|text-bb-accent/);
    expect(titleBar.getByRole('button', { name: 'Center on Page' })).toBeInTheDocument();
    expect(titleBar.getByRole('radiogroup', { name: 'Reference point' })).toBeInTheDocument();
    expect(titleBar.getByRole('radiogroup', { name: 'Display Unit' })).toBeInTheDocument();
  });

  it('displays correct values from selected object bounds', () => {
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'] });
    render(<TransformSection />);
    const inputs = screen.getAllByRole('spinbutton');
    // X=10, Y=20, W=50, H=50
    expect(inputs[IDX_X]).toHaveProperty('value', '10');
    expect(inputs[IDX_Y]).toHaveProperty('value', '20');
    expect(inputs[IDX_W]).toHaveProperty('value', '50');
    expect(inputs[IDX_H]).toHaveProperty('value', '50');
  });

  it('displays Y position relative to a bottom-left machine origin', () => {
    useProjectStore.setState({ project: makeBottomLeftProject(), selectedObjectIds: ['obj1'] });
    render(<TransformSection />);
    const inputs = screen.getAllByRole('spinbutton');

    expect(inputs[IDX_X]).toHaveProperty('value', '10');
    expect(inputs[IDX_Y]).toHaveProperty('value', '280');
  });

  it('field edit commits updateObject with new bounds on blur', () => {
    const updateObject = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'], updateObject });
    render(<TransformSection />);
    const inputs = screen.getAllByRole('spinbutton');
    // Change X from 10 to 15
    typeAndCommit(inputs[IDX_X], '15');
    expect(updateObject).toHaveBeenCalledWith('obj1', {
      bounds: { min: { x: 15, y: 20 }, max: { x: 65, y: 70 } },
    });
  });

  it('Y edit converts from bottom-left machine coordinates back to canvas coordinates', () => {
    const updateObject = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project: makeBottomLeftProject(), selectedObjectIds: ['obj1'], updateObject });
    render(<TransformSection />);
    const inputs = screen.getAllByRole('spinbutton');

    typeAndCommit(inputs[IDX_Y], '270');

    expect(updateObject).toHaveBeenCalledWith('obj1', {
      bounds: { min: { x: 10, y: 30 }, max: { x: 60, y: 80 } },
    });
  });

  it.each([
    { selectedId: 'outer', isolationPath: [], movedIds: ['outer', 'inner', 'obj1', 'obj2'] },
    { selectedId: 'inner', isolationPath: ['outer'], movedIds: ['inner', 'obj1'] },
  ])('moves $selectedId and its members when X and Y are edited', async ({
    selectedId, isolationPath, movedIds,
  }) => {
    const project = makeBottomLeftProject();
    const leaf = project.objects[0];
    const sibling = makeProjectObject({
      ...leaf,
      id: 'obj2',
      bounds: { min: { x: 80, y: 20 }, max: { x: 130, y: 70 } },
    });
    const inner = makeProjectObject({
      id: 'inner', layer_id: 'l1', bounds: leaf.bounds,
      data: { type: 'group', children: [leaf.id] },
    });
    const outer = makeProjectObject({
      id: 'outer', layer_id: 'l1', bounds: { min: leaf.bounds.min, max: sibling.bounds.max },
      data: { type: 'group', children: [inner.id, sibling.id] },
    });
    const objects = [outer, inner, leaf, sibling];
    let backendProject = { ...project, objects };
    const invokeMock = vi.mocked(invoke);
    invokeMock.mockClear();
    await invokeMock.withImplementation(async (command, args) => {
      if (command === 'get_project') return backendProject;
      if (command === 'update_object') return objects.find((object) => object.id === selectedId);
      if (command === 'nudge_objects') {
        const { objectIds, dx, dy } = args as { objectIds: string[]; dx: number; dy: number };
        backendProject = {
          ...backendProject,
          objects: backendProject.objects.map((object) => objectIds.includes(object.id) ? {
            ...object,
            bounds: {
              min: { x: object.bounds.min.x + dx, y: object.bounds.min.y + dy },
              max: { x: object.bounds.max.x + dx, y: object.bounds.max.y + dy },
            },
          } : object),
        };
        return undefined;
      }
      return null;
    }, async () => {
      useUiStore.setState({ selectionIsolationPath: isolationPath });
      useProjectStore.setState({ project: backendProject, selectedObjectIds: [selectedId] });
      render(<TransformSection />);
      const inputs = screen.getAllByRole('spinbutton');

      await act(async () => {
        typeAndCommit(inputs[IDX_X], '15');
        typeAndCommit(inputs[IDX_Y], '270');
      });

      expect(invokeMock).toHaveBeenCalledWith('nudge_objects', { objectIds: movedIds, dx: 5, dy: 0 });
      expect(invokeMock).toHaveBeenCalledWith('nudge_objects', { objectIds: movedIds, dx: 0, dy: 10 });
      expect(useProjectStore.getState().project?.objects).toEqual(backendProject.objects);
      expect(inputs[IDX_X]).toHaveProperty('value', '15');
      expect(inputs[IDX_Y]).toHaveProperty('value', '270');
    });
  });

  it('Lock aspect constrains dimensions proportionally', () => {
    const updateObject = vi.fn().mockResolvedValue(undefined);
    const project = makeProject();
    project.objects[0].lock_aspect_ratio = true;
    useProjectStore.setState({ project, selectedObjectIds: ['obj1'], updateObject });
    render(<TransformSection />);
    // Change W from 50 to 100 — H should scale to 100 too (1:1 aspect)
    const inputs = screen.getAllByRole('spinbutton');
    typeAndCommit(inputs[IDX_W], '100');
    expect(updateObject).toHaveBeenCalledWith('obj1', {
      bounds: { min: { x: 10, y: 20 }, max: { x: 110, y: 120 } },
    });
  });

  it('Anchor grid renders 9 radios', () => {
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'] });
    render(<TransformSection />);
    const group = screen.getByRole('radiogroup', { name: 'Reference point' });
    expect(within(group).getAllByRole('radio')).toHaveLength(9);
  });

  it('saves the selected reference point and restores it after reloading settings', async () => {
    const project = makeBottomLeftProject();
    useProjectStore.setState({ project, selectedObjectIds: ['obj1'] });
    useAppStore.setState({ settings: makeAppSettings() });
    const savedSettings = makeAppSettings({ transform_anchor: 'bottom_left' });
    vi.mocked(invoke).mockResolvedValueOnce(savedSettings);
    render(<TransformSection />);

    await act(async () => {
      fireEvent.click(screen.getByRole('radio', { name: 'Bottom left' }));
    });
    expect(invoke).toHaveBeenCalledWith('update_app_settings', { transformAnchor: 'bottom_left' });
    expect(screen.getByRole('radio', { name: 'Bottom left' }).getAttribute('aria-checked')).toBe('true');
    expect(screen.getAllByRole('spinbutton')[IDX_Y]).toHaveProperty('value', '230');

    cleanup();
    useUiStore.setState(initialUiState, true);
    useAppStore.setState(initialAppState, true);
    vi.mocked(invoke).mockResolvedValueOnce(savedSettings);
    await act(async () => {
      await useAppStore.getState().fetchSettings();
    });
    render(<TransformSection />);
    expect(screen.getByRole('radio', { name: 'Bottom left' }).getAttribute('aria-checked')).toBe('true');
    expect(screen.getAllByRole('spinbutton')[IDX_Y]).toHaveProperty('value', '230');
    expect(useProjectStore.getState().project).toBe(project);
  });

  it('keeps a saved reference point independent of the machine origin', () => {
    useProjectStore.setState({ project: makeBottomLeftProject(), selectedObjectIds: ['obj1'] });
    useAppStore.setState({ settings: makeAppSettings({ transform_anchor: 'center' }) });
    render(<TransformSection />);
    expect(screen.getByRole('radio', { name: 'Center' }).getAttribute('aria-checked')).toBe('true');
    expect(screen.getAllByRole('spinbutton')[IDX_Y]).toHaveProperty('value', '255');
  });

  it('retains the saved reference point and reports a failed settings update', async () => {
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'] });
    useAppStore.setState({ settings: makeAppSettings({ transform_anchor: 'center' }) });
    useNotificationStore.setState({ notifications: [] });
    vi.mocked(invoke).mockRejectedValueOnce(new Error('Could not save preferences'));
    render(<TransformSection />);
    await act(async () => {
      fireEvent.click(screen.getByRole('radio', { name: 'Bottom left' }));
    });
    expect(screen.getByRole('radio', { name: 'Center' }).getAttribute('aria-checked')).toBe('true');
    const notifications = useNotificationStore.getState().notifications;
    expect(notifications[notifications.length - 1]?.message).toBe('Could not save preferences');
  });

  it('places Fit Selection beside Center on Page before the anchor grid', () => {
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'] });
    render(<TransformSection />);

    const centerButton = screen.getByRole('button', { name: 'Center on Page' });
    const fitSelectionButton = screen.getByRole('button', { name: 'Fit Selection' });
    const firstAnchor = screen.getByRole('radio', { name: 'Top left' });
    const titleBar = screen.getByTestId('transform-title-bar');
    expect(titleBar).toContainElement(centerButton);
    expect(titleBar).toContainElement(fitSelectionButton);
    expect(centerButton.compareDocumentPosition(fitSelectionButton) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(fitSelectionButton.compareDocumentPosition(firstAnchor) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it('fits the visual selection bounds from the Transform header', () => {
    const zoomToFit = vi.fn();
    const project = makeProject();
    project.objects[0].transform = { a: 1, b: 0.4, c: 0.5, d: 1, tx: 0, ty: 0 };
    useProjectStore.setState({ project, selectedObjectIds: ['obj1'] });
    useUiStore.setState({ zoomToFit });
    setCanvasViewportSize({ width: 1000, height: 600 });

    render(<TransformSection />);
    fireEvent.click(screen.getByRole('button', { name: 'Fit Selection' }));

    expect(zoomToFit).toHaveBeenCalledWith(
      expect.objectContaining({ x: expect.any(Number), y: expect.any(Number) }),
      expect.any(Number),
    );
  });

  it('toggles every transform lock from the header and changes its icon', () => {
    const updateObjectTransformState = vi.fn().mockResolvedValue(true);
    useProjectStore.setState({
      project: makeProject(),
      selectedObjectIds: ['obj1'],
      updateObjectTransformState,
    });

    const { rerender } = render(<TransformSection />);
    const lockAllButton = screen.getByRole('button', { name: 'Lock all transforms' });
    // The name says the next action, so the state is not announced as pressed.
    expect(lockAllButton).not.toHaveAttribute('aria-pressed');
    expect(lockAllButton.className).not.toContain('text-bb-accent');
    fireEvent.click(lockAllButton);
    expect(updateObjectTransformState).toHaveBeenCalledWith(['obj1'], {
      transformLocks: makeTransformLocks({
        move_enabled: false,
        size_enabled: false,
        rotate_enabled: false,
        shear_enabled: false,
      }),
      lockAspectRatio: true,
    });

    const lockedProject = makeProject();
    lockedProject.objects[0].transform_locks = makeTransformLocks({
      move_enabled: false,
      size_enabled: false,
      rotate_enabled: false,
      shear_enabled: false,
    });
    lockedProject.objects[0].lock_aspect_ratio = true;
    act(() => useProjectStore.setState({ project: lockedProject }));
    rerender(<TransformSection />);

    const unlockAllButton = screen.getByRole('button', { name: 'Unlock all transforms' });
    expect(unlockAllButton).not.toHaveAttribute('aria-pressed');
    expect(unlockAllButton.className).toContain('text-bb-accent');
    fireEvent.click(unlockAllButton);
    expect(updateObjectTransformState).toHaveBeenLastCalledWith(['obj1'], {
      transformLocks: makeTransformLocks(),
      lockAspectRatio: false,
    });
  });

  it('centers the selected object on the page from the Transform header', () => {
    const moveObjectsTo = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({
      project: makeProject(),
      selectedObjectIds: ['obj1'],
      moveObjectsTo,
    });

    render(<TransformSection />);
    fireEvent.click(screen.getByRole('button', { name: 'Center on Page' }));

    expect(moveObjectsTo).toHaveBeenCalledWith(['obj1'], 175, 175);
  });

  it('renders Rotate and Scale % fields', () => {
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'] });
    render(<TransformSection />);
    expect(screen.getByRole('spinbutton', { name: 'Rotation' })).toBeDefined();
    // Scale % fields are unlabeled — verify they exist as spinbuttons
    const inputs = screen.getAllByRole('spinbutton');
    expect(inputs[IDX_SCALE_X]).toHaveProperty('value', '100');
    expect(inputs[IDX_SCALE_Y]).toHaveProperty('value', '100');
  });

  it('reports transform-aware width and height after shear', () => {
    const project = makeProject();
    project.objects[0].transform = { a: 1, b: 0.4, c: 0.5, d: 1, tx: 0, ty: 0 };
    useProjectStore.setState({ project, selectedObjectIds: ['obj1'] });

    render(<TransformSection />);

    const inputs = screen.getAllByRole('spinbutton');
    expect(inputs[IDX_W]).toHaveProperty('value', '75');
    expect(inputs[IDX_H]).toHaveProperty('value', '70');
  });

  it('translates a visible sheared width edit back to the raw object bounds', () => {
    const updateObject = vi.fn().mockResolvedValue(undefined);
    const project = makeProject();
    project.objects[0].transform = { a: 1, b: 0, c: 0.5, d: 1, tx: 0, ty: 0 };
    useProjectStore.setState({ project, selectedObjectIds: ['obj1'], updateObject });

    render(<TransformSection />);
    const inputs = screen.getAllByRole('spinbutton');
    typeAndCommit(inputs[IDX_W], '100');

    expect(updateObject).toHaveBeenCalledTimes(1);
    const updates = updateObject.mock.calls[0][1];
    expect(updates.bounds.min.x).toBeCloseTo(10);
    expect(updates.bounds.max.x).toBeCloseTo(85);
    expect(updates.bounds.min.y).toBeCloseTo(20);
    expect(updates.bounds.max.y).toBeCloseTo(70);
  });

  it('puts each object transform lock beside the fields it governs', () => {
    const updateObjectTransformState = vi.fn().mockResolvedValue(true);
    useProjectStore.setState({
      project: makeProject(),
      selectedObjectIds: ['obj1'],
      updateObjectTransformState,
    });

    render(<TransformSection />);

    expect(screen.queryByTestId('transform-lock-controls')).toBeNull();
    const moveLock = screen.getByRole('button', { name: 'Move' });
    expect(screen.getByRole('button', { name: 'Size' })).toBeDefined();
    expect(screen.getByRole('button', { name: 'Rotate' })).toBeDefined();
    expect(screen.getByRole('button', { name: 'Shear' })).toBeDefined();
    expect(moveLock.getAttribute('aria-pressed')).toBe('false');
    fireEvent.click(moveLock);
    expect(updateObjectTransformState).toHaveBeenCalledWith(['obj1'], {
      transformLockKey: 'move_enabled',
      transformEnabled: false,
    });
  });

  it('uses the same padlock vocabulary for proportional W/H sizing', () => {
    const updateObjectTransformState = vi.fn().mockResolvedValue(true);
    useProjectStore.setState({
      project: makeProject(),
      selectedObjectIds: ['obj1'],
      updateObjectTransformState,
    });

    const { rerender } = render(<TransformSection />);

    const aspectButton = screen.getByRole('button', { name: 'Lock aspect ratio' });
    expect(aspectButton.getAttribute('aria-pressed')).toBe('false');
    fireEvent.click(aspectButton);
    expect(updateObjectTransformState).toHaveBeenCalledWith(['obj1'], { lockAspectRatio: true });
    const lockedProject = makeProject();
    lockedProject.objects[0].lock_aspect_ratio = true;
    act(() => {
      useProjectStore.setState({ project: lockedProject });
    });
    rerender(<TransformSection />);
    expect(screen.getByRole('button', { name: 'Lock aspect ratio' }).getAttribute('aria-pressed')).toBe('true');
  });

  it('exposes a distinct aspect link directly between the scale fields', () => {
    const updateObjectTransformState = vi.fn().mockResolvedValue(true);
    useProjectStore.setState({
      project: makeProject(),
      selectedObjectIds: ['obj1'],
      updateObjectTransformState,
    });

    const { rerender } = render(<TransformSection />);

    const aspectLink = screen.getByRole('button', { name: 'Lock aspect ratio (SX / SY)' });
    expect(aspectLink.getAttribute('aria-pressed')).toBe('false');
    fireEvent.click(aspectLink);
    expect(updateObjectTransformState).toHaveBeenCalledWith(['obj1'], { lockAspectRatio: true });

    const lockedProject = makeProject();
    lockedProject.objects[0].lock_aspect_ratio = true;
    act(() => {
      useProjectStore.setState({ project: lockedProject });
    });
    rerender(<TransformSection />);

    const linkedAspect = screen.getByRole('button', { name: 'Lock aspect ratio (SX / SY)' });
    expect(linkedAspect.getAttribute('aria-pressed')).toBe('true');
    expect(linkedAspect.className).toContain('text-bb-accent');
  });

  it('uses the cyan active color for every locked transform control', () => {
    const project = makeProject();
    project.objects[0].transform_locks = makeTransformLocks({
      move_enabled: false,
      size_enabled: false,
      rotate_enabled: false,
      shear_enabled: false,
    });
    useProjectStore.setState({ project, selectedObjectIds: ['obj1'] });
    project.objects[0].lock_aspect_ratio = true;

    render(<TransformSection />);

    const lockButtons = [
      screen.getByRole('button', { name: 'Move' }),
      screen.getByRole('button', { name: 'Lock aspect ratio' }),
      screen.getByRole('button', { name: 'Lock aspect ratio (SX / SY)' }),
      screen.getByRole('button', { name: 'Size' }),
      screen.getByRole('button', { name: 'Rotate' }),
      screen.getByRole('button', { name: 'Shear' }),
    ];
    lockButtons.forEach((button) => {
      expect(button.className).toContain('text-bb-accent');
      expect(button.className).not.toContain('text-bb-text-dim');
    });
  });

  it('X change is blocked when position is locked', () => {
    const updateObject = vi.fn().mockResolvedValue(undefined);
    const proj = makeProject();
    proj.objects[0].transform_locks = makeTransformLocks({ move_enabled: false });
    useProjectStore.setState({ project: proj, selectedObjectIds: ['obj1'], updateObject });
    useNotificationStore.setState({ notifications: [] });
    render(<TransformSection />);
    const inputs = screen.getAllByRole('spinbutton');
    typeAndCommit(inputs[IDX_X], '15');
    expect(updateObject).not.toHaveBeenCalled();
    const notifications = useNotificationStore.getState().notifications;
    expect(notifications[notifications.length - 1]?.message).toContain('Position is locked');
  });

  it('keeps transform locks isolated between objects on the same layer', () => {
    const project = makeProject();
    project.objects[0].transform_locks = makeTransformLocks({ move_enabled: false });
    project.objects.push(makeProjectObject({
      id: 'obj2',
      name: 'Rect2',
      layer_id: 'l1',
      bounds: { min: { x: 80, y: 20 }, max: { x: 130, y: 70 } },
      data: {
        type: 'shape',
        kind: 'rectangle',
        width: 50,
        height: 50,
        corner_radius: 0,
      },
    }));
    useProjectStore.setState({ project, selectedObjectIds: ['obj1'] });
    const { rerender } = render(<TransformSection />);
    expect(screen.getByRole('button', { name: 'Move' }).getAttribute('aria-pressed')).toBe('true');

    act(() => useProjectStore.setState({ selectedObjectIds: ['obj2'] }));
    rerender(<TransformSection />);
    expect(screen.getByRole('button', { name: 'Move' }).getAttribute('aria-pressed')).toBe('false');
  });

  it('W change is blocked when scale is locked', () => {
    const updateObject = vi.fn().mockResolvedValue(undefined);
    const proj = makeProject();
    proj.objects[0].transform_locks = makeTransformLocks({ size_enabled: false });
    useProjectStore.setState({ project: proj, selectedObjectIds: ['obj1'], updateObject });
    useNotificationStore.setState({ notifications: [] });
    render(<TransformSection />);
    const inputs = screen.getAllByRole('spinbutton');
    typeAndCommit(inputs[IDX_W], '100');
    expect(updateObject).not.toHaveBeenCalled();
    const notifications = useNotificationStore.getState().notifications;
    expect(notifications[notifications.length - 1]?.message).toContain('Scale is locked');
  });

  it('rotation field calls rotateObjects', () => {
    const rotateObjects = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'], rotateObjects });
    render(<TransformSection />);
    const inputs = screen.getAllByRole('spinbutton');
    typeAndCommit(inputs[IDX_ROT], '45');
    expect(rotateObjects).toHaveBeenCalledWith(['obj1'], 45);
  });

  it('rotation is blocked when rotation is locked', () => {
    const rotateObjects = vi.fn().mockResolvedValue(undefined);
    const proj = makeProject();
    proj.objects[0].transform_locks = makeTransformLocks({ rotate_enabled: false });
    useProjectStore.setState({ project: proj, selectedObjectIds: ['obj1'], rotateObjects });
    useNotificationStore.setState({ notifications: [] });
    render(<TransformSection />);
    const inputs = screen.getAllByRole('spinbutton');
    typeAndCommit(inputs[IDX_ROT], '45');
    expect(rotateObjects).not.toHaveBeenCalled();
    const notifications = useNotificationStore.getState().notifications;
    expect(notifications[notifications.length - 1]?.message).toContain('Rotation is locked');
  });

  it('W change with center anchor adjusts both min and max', async () => {
    const updateObject = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'], updateObject });
    render(<TransformSection />);
    // Select center anchor (5th button in grid = index 4 of anchor buttons)
    vi.mocked(invoke).mockResolvedValueOnce(makeAppSettings({ transform_anchor: 'center' }));
    await act(async () => { fireEvent.click(screen.getByRole('radio', { name: 'Center' })); });
    // Change W from 50 to 100 — center should stay fixed at 35 (10 + 50/2)
    const inputs = screen.getAllByRole('spinbutton');
    typeAndCommit(inputs[IDX_W], '100');
    // anchor X = 10 + (1/2)*50 = 35, newMinX = 35 - (1/2)*100 = -15
    expect(updateObject).toHaveBeenCalledWith('obj1', {
      bounds: { min: { x: -15, y: 20 }, max: { x: 85, y: 70 } },
    });
  });

  it('renders nothing when nothing is selected', () => {
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: [] });
    const { container } = render(<TransformSection />);
    expect(container.firstChild).toBeNull();
  });

  it('X change is blocked when object is locked', () => {
    const updateObject = vi.fn().mockResolvedValue(undefined);
    const proj = makeProject();
    proj.objects[0].locked = true;
    useProjectStore.setState({ project: proj, selectedObjectIds: ['obj1'], updateObject });
    useNotificationStore.setState({ notifications: [] });
    render(<TransformSection />);
    const inputs = screen.getAllByRole('spinbutton');
    typeAndCommit(inputs[IDX_X], '15');
    expect(updateObject).not.toHaveBeenCalled();
    const notifications = useNotificationStore.getState().notifications;
    expect(notifications[notifications.length - 1]?.message).toContain('Object is locked');
  });

  it('rotation is blocked when object is locked', () => {
    const rotateObjects = vi.fn().mockResolvedValue(undefined);
    const proj = makeProject();
    proj.objects[0].locked = true;
    useProjectStore.setState({ project: proj, selectedObjectIds: ['obj1'], rotateObjects });
    useNotificationStore.setState({ notifications: [] });
    render(<TransformSection />);
    const inputs = screen.getAllByRole('spinbutton');
    typeAndCommit(inputs[IDX_ROT], '45');
    expect(rotateObjects).not.toHaveBeenCalled();
    const notifications = useNotificationStore.getState().notifications;
    expect(notifications[notifications.length - 1]?.message).toContain('Object is locked');
  });
});

const makeMultiProject = () => ({
  ...makeProjectFixture({
    metadata: { format_version: '1', app_version: '0.1.0', project_id: 'p1', project_name: 'Test', created_at: '', modified_at: '' },
    layers: [makeLayer({ id: 'l1', name: 'L1', operation: 'line', color_tag: '#ff0000' })],
    assets: [],
  }),
  objects: [
    makeProjectObject({
      id: 'obj1', name: 'Rect1',
      bounds: { min: { x: 10, y: 20 }, max: { x: 60, y: 70 } },
      layer_id: 'l1',
      data: { type: 'shape' as const, kind: 'rectangle' as const, width: 50, height: 50, corner_radius: 0 },
    }),
    makeProjectObject({
      id: 'obj2', name: 'Rect2',
      bounds: { min: { x: 100, y: 20 }, max: { x: 150, y: 70 } },
      layer_id: 'l1', z_index: 1,
      data: { type: 'shape' as const, kind: 'rectangle' as const, width: 50, height: 50, corner_radius: 0 },
      created_at: '2026-01-01T00:00:01Z',
    }),
  ],
});

describe('TransformSection — multi-selection', () => {
  it('displays selection bounding box when multiple objects selected', () => {
    useProjectStore.setState({ project: makeMultiProject(), selectedObjectIds: ['obj1', 'obj2'] });
    render(<TransformSection />);
    const inputs = screen.getAllByRole('spinbutton');
    // Selection bbox: min(10,100)=10, max(60,150)=150 → X=10, W=140
    // Y: min(20,20)=20, max(70,70)=70 → Y=20, H=50
    expect(inputs[IDX_X]).toHaveProperty('value', '10');
    expect(inputs[IDX_W]).toHaveProperty('value', '140');
    expect(inputs[IDX_Y]).toHaveProperty('value', '20');
    expect(inputs[IDX_H]).toHaveProperty('value', '50');
  });

  it('X change calls nudgeObjects for multi-selection', () => {
    const nudgeObjects = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project: makeMultiProject(), selectedObjectIds: ['obj1', 'obj2'], nudgeObjects });
    render(<TransformSection />);
    const inputs = screen.getAllByRole('spinbutton');
    // Move X from 10 to 20 → dx=10
    typeAndCommit(inputs[IDX_X], '20');
    expect(nudgeObjects).toHaveBeenCalledWith(['obj1', 'obj2'], 10, 0);
  });

  it('Y change calls nudgeObjects for multi-selection', () => {
    const nudgeObjects = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project: makeMultiProject(), selectedObjectIds: ['obj1', 'obj2'], nudgeObjects });
    render(<TransformSection />);
    const inputs = screen.getAllByRole('spinbutton');
    // Move Y from 20 to 30 → dy=10
    typeAndCommit(inputs[IDX_Y], '30');
    expect(nudgeObjects).toHaveBeenCalledWith(['obj1', 'obj2'], 0, 10);
  });

  it('centers the combined selection bounds on the page', () => {
    const moveObjectsTo = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({
      project: makeMultiProject(),
      selectedObjectIds: ['obj1', 'obj2'],
      moveObjectsTo,
    });

    render(<TransformSection />);
    fireEvent.click(screen.getByRole('button', { name: 'Center on Page' }));

    expect(moveObjectsTo).toHaveBeenCalledWith(['obj1', 'obj2'], 130, 175);
  });

  it('W change calls updateObject for each selected object (proportional scale)', () => {
    const updateObject = vi.fn().mockResolvedValue(undefined);
    const updateObjectBoundsBatch = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project: makeMultiProject(), selectedObjectIds: ['obj1', 'obj2'], updateObject, updateObjectBoundsBatch });
    render(<TransformSection />);
    const inputs = screen.getAllByRole('spinbutton');
    // Selection W=140. Change to 280 → sx=2. Anchor at top_left (col=0) → anchorX=10
    // obj1: min.x = 10 + (10-10)*2 = 10, max.x = 10 + (60-10)*2 = 110
    // obj2: min.x = 10 + (100-10)*2 = 190, max.x = 10 + (150-10)*2 = 290
    typeAndCommit(inputs[IDX_W], '280');
    expect(updateObject).not.toHaveBeenCalled();
    expect(updateObjectBoundsBatch).toHaveBeenCalledTimes(1);
    expect(updateObjectBoundsBatch).toHaveBeenCalledWith([
      { id: 'obj1', bounds: { min: { x: 10, y: 20 }, max: { x: 110, y: 70 } } },
      { id: 'obj2', bounds: { min: { x: 190, y: 20 }, max: { x: 290, y: 70 } } },
    ]);
  });

  it('H change uses one batch bounds update for multi-selection', () => {
    const updateObject = vi.fn().mockResolvedValue(undefined);
    const updateObjectBoundsBatch = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project: makeMultiProject(), selectedObjectIds: ['obj1', 'obj2'], updateObject, updateObjectBoundsBatch });
    render(<TransformSection />);
    const inputs = screen.getAllByRole('spinbutton');
    typeAndCommit(inputs[IDX_H], '100');
    expect(updateObject).not.toHaveBeenCalled();
    expect(updateObjectBoundsBatch).toHaveBeenCalledTimes(1);
    expect(updateObjectBoundsBatch).toHaveBeenCalledWith([
      { id: 'obj1', bounds: { min: { x: 10, y: 20 }, max: { x: 60, y: 120 } } },
      { id: 'obj2', bounds: { min: { x: 100, y: 20 }, max: { x: 150, y: 120 } } },
    ]);
  });

  it('rotation calls rotateObjects with all selected IDs', () => {
    const rotateObjects = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project: makeMultiProject(), selectedObjectIds: ['obj1', 'obj2'], rotateObjects });
    render(<TransformSection />);
    const inputs = screen.getAllByRole('spinbutton');
    typeAndCommit(inputs[IDX_ROT], '45');
    expect(rotateObjects).toHaveBeenCalledWith(['obj1', 'obj2'], 45);
  });
});

describe('TransformSection — Scale X/Y', () => {
  it('Scale X only changes width', () => {
    const updateObject = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'], updateObject });
    render(<TransformSection />);
    const inputs = screen.getAllByRole('spinbutton');
    // Scale X to 200% — width doubles, height unchanged
    typeAndCommit(inputs[IDX_SCALE_X], '200');
    expect(updateObject).toHaveBeenCalledWith('obj1', {
      bounds: { min: { x: 10, y: 20 }, max: { x: 110, y: 70 } },
    });
  });

  it('keeps the committed scale percentage after the bounds update and scales from that baseline', () => {
    const updateObject = vi.fn().mockResolvedValue(undefined);
    const project = makeProject();
    useProjectStore.setState({ project, selectedObjectIds: ['obj1'], updateObject });
    render(<TransformSection />);

    let inputs = screen.getAllByRole('spinbutton');
    typeAndCommit(inputs[IDX_SCALE_X], '150');
    expect(updateObject).toHaveBeenLastCalledWith('obj1', {
      bounds: { min: { x: 10, y: 20 }, max: { x: 85, y: 70 } },
    });

    act(() => {
      useProjectStore.setState({
        project: {
          ...project,
          objects: [{
            ...project.objects[0],
            bounds: { min: { x: 10, y: 20 }, max: { x: 85, y: 70 } },
          }],
        },
      });
    });

    inputs = screen.getAllByRole('spinbutton');
    expect(inputs[IDX_SCALE_X]).toHaveProperty('value', '150');
    typeAndCommit(inputs[IDX_SCALE_X], '200');
    expect(updateObject).toHaveBeenLastCalledWith('obj1', {
      bounds: { min: { x: 10, y: 20 }, max: { x: 110, y: 70 } },
    });

    act(() => {
      useProjectStore.setState({ project });
    });
    inputs = screen.getAllByRole('spinbutton');
    expect(inputs[IDX_SCALE_X]).toHaveProperty('value', '100');
  });

  it('Scale Y only changes height', () => {
    const updateObject = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'], updateObject });
    render(<TransformSection />);
    const inputs = screen.getAllByRole('spinbutton');
    // Scale Y to 200% — height doubles, width unchanged
    typeAndCommit(inputs[IDX_SCALE_Y], '200');
    expect(updateObject).toHaveBeenCalledWith('obj1', {
      bounds: { min: { x: 10, y: 20 }, max: { x: 60, y: 120 } },
    });
  });

  it('locked Scale X changes width and height proportionally', () => {
    const updateObject = vi.fn().mockResolvedValue(undefined);
    const project = makeProject();
    project.objects[0].lock_aspect_ratio = true;
    useProjectStore.setState({ project, selectedObjectIds: ['obj1'], updateObject });
    render(<TransformSection />);
    const inputs = screen.getAllByRole('spinbutton');
    typeAndCommit(inputs[IDX_SCALE_X], '200');
    expect(updateObject).toHaveBeenCalledWith('obj1', {
      bounds: { min: { x: 10, y: 20 }, max: { x: 110, y: 120 } },
    });
  });

  it('locked Scale Y changes width and height proportionally', () => {
    const updateObject = vi.fn().mockResolvedValue(undefined);
    const project = makeProject();
    project.objects[0].lock_aspect_ratio = true;
    useProjectStore.setState({ project, selectedObjectIds: ['obj1'], updateObject });
    render(<TransformSection />);
    const inputs = screen.getAllByRole('spinbutton');
    typeAndCommit(inputs[IDX_SCALE_Y], '200');
    expect(updateObject).toHaveBeenCalledWith('obj1', {
      bounds: { min: { x: 10, y: 20 }, max: { x: 110, y: 120 } },
    });
  });

  it('multi-selection Scale X uses one batch bounds update', () => {
    const updateObject = vi.fn().mockResolvedValue(undefined);
    const updateObjectBoundsBatch = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project: makeMultiProject(), selectedObjectIds: ['obj1', 'obj2'], updateObject, updateObjectBoundsBatch });
    render(<TransformSection />);
    const inputs = screen.getAllByRole('spinbutton');
    typeAndCommit(inputs[IDX_SCALE_X], '200');
    expect(updateObject).not.toHaveBeenCalled();
    expect(updateObjectBoundsBatch).toHaveBeenCalledTimes(1);
    expect(updateObjectBoundsBatch).toHaveBeenCalledWith([
      { id: 'obj1', bounds: { min: { x: 10, y: 20 }, max: { x: 110, y: 70 } } },
      { id: 'obj2', bounds: { min: { x: 190, y: 20 }, max: { x: 290, y: 70 } } },
    ]);
  });

  it('multi-selection Scale Y uses one batch bounds update', () => {
    const updateObject = vi.fn().mockResolvedValue(undefined);
    const updateObjectBoundsBatch = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project: makeMultiProject(), selectedObjectIds: ['obj1', 'obj2'], updateObject, updateObjectBoundsBatch });
    render(<TransformSection />);
    const inputs = screen.getAllByRole('spinbutton');
    typeAndCommit(inputs[IDX_SCALE_Y], '200');
    expect(updateObject).not.toHaveBeenCalled();
    expect(updateObjectBoundsBatch).toHaveBeenCalledTimes(1);
    expect(updateObjectBoundsBatch).toHaveBeenCalledWith([
      { id: 'obj1', bounds: { min: { x: 10, y: 20 }, max: { x: 60, y: 120 } } },
      { id: 'obj2', bounds: { min: { x: 100, y: 20 }, max: { x: 150, y: 120 } } },
    ]);
  });

  it('locked multi-selection percentage scaling preserves the selection aspect ratio', () => {
    const updateObjectBoundsBatch = vi.fn().mockResolvedValue(undefined);
    const project = makeMultiProject();
    project.objects.forEach((object) => { object.lock_aspect_ratio = true; });
    useProjectStore.setState({
      project,
      selectedObjectIds: ['obj1', 'obj2'],
      updateObjectBoundsBatch,
    });
    render(<TransformSection />);
    const inputs = screen.getAllByRole('spinbutton');
    typeAndCommit(inputs[IDX_SCALE_X], '200');
    expect(updateObjectBoundsBatch).toHaveBeenCalledWith([
      { id: 'obj1', bounds: { min: { x: 10, y: 20 }, max: { x: 110, y: 120 } } },
      { id: 'obj2', bounds: { min: { x: 190, y: 20 }, max: { x: 290, y: 120 } } },
    ]);
  });
});

describe('TransformSection — buffered commit semantics', () => {
  it('typing partial values does not commit; blur commits once with the final value', () => {
    const updateObject = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'], updateObject });
    render(<TransformSection />);
    const inputs = screen.getAllByRole('spinbutton');
    // Typing "100" arrives as three keystrokes: 1, 10, 100
    fireEvent.change(inputs[IDX_X], { target: { value: '1' } });
    fireEvent.change(inputs[IDX_X], { target: { value: '10' } });
    fireEvent.change(inputs[IDX_X], { target: { value: '100' } });
    expect(updateObject).not.toHaveBeenCalled();
    expect(inputs[IDX_X]).toHaveProperty('value', '100');
    fireEvent.blur(inputs[IDX_X]);
    expect(updateObject).toHaveBeenCalledTimes(1);
    expect(updateObject).toHaveBeenCalledWith('obj1', {
      bounds: { min: { x: 100, y: 20 }, max: { x: 150, y: 70 } },
    });
  });

  it('Enter commits the typed value and blur does not double-commit', () => {
    const updateObject = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'], updateObject });
    render(<TransformSection />);
    const inputs = screen.getAllByRole('spinbutton');
    fireEvent.change(inputs[IDX_X], { target: { value: '15' } });
    expect(updateObject).not.toHaveBeenCalled();
    fireEvent.keyDown(inputs[IDX_X], { key: 'Enter' });
    expect(updateObject).toHaveBeenCalledTimes(1);
    expect(updateObject).toHaveBeenCalledWith('obj1', {
      bounds: { min: { x: 15, y: 20 }, max: { x: 65, y: 70 } },
    });
    fireEvent.blur(inputs[IDX_X]);
    expect(updateObject).toHaveBeenCalledTimes(1);
  });

  it('Escape reverts the buffer to the committed value without committing', () => {
    const updateObject = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'], updateObject });
    render(<TransformSection />);
    const inputs = screen.getAllByRole('spinbutton');
    fireEvent.change(inputs[IDX_X], { target: { value: '999' } });
    expect(inputs[IDX_X]).toHaveProperty('value', '999');
    fireEvent.keyDown(inputs[IDX_X], { key: 'Escape' });
    expect(inputs[IDX_X]).toHaveProperty('value', '10');
    fireEvent.blur(inputs[IDX_X]);
    expect(updateObject).not.toHaveBeenCalled();
  });

  it.each(['blur', 'Enter', 'Escape'])('clearing the field and finishing with %s reverts without committing', (finish) => {
    const updateObject = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'], updateObject });
    render(<TransformSection />);
    const inputs = screen.getAllByRole('spinbutton');
    fireEvent.change(inputs[IDX_W], { target: { value: '' } });
    expect(inputs[IDX_W]).toHaveProperty('value', '');
    if (finish === 'blur') fireEvent.blur(inputs[IDX_W]);
    else fireEvent.keyDown(inputs[IDX_W], { key: finish });
    expect(updateObject).not.toHaveBeenCalled();
    expect(inputs[IDX_W]).toHaveProperty('value', '50');
  });

  it('external bounds updates do not clobber a pending typed value', () => {
    const updateObject = vi.fn().mockResolvedValue(undefined);
    const project = makeProject();
    useProjectStore.setState({ project, selectedObjectIds: ['obj1'], updateObject });
    render(<TransformSection />);
    const inputs = screen.getAllByRole('spinbutton');
    fireEvent.change(inputs[IDX_X], { target: { value: '42' } });
    act(() => {
      useProjectStore.setState({
        project: {
          ...project,
          objects: [{ ...project.objects[0], bounds: { min: { x: 30, y: 20 }, max: { x: 80, y: 70 } } }],
        },
      });
    });
    expect(inputs[IDX_X]).toHaveProperty('value', '42');
  });

  it('stepper arrow click commits immediately without blur', () => {
    const rotateObjects = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'], rotateObjects });
    render(<TransformSection />);
    const inputs = screen.getAllByRole('spinbutton');
    // NumberStepper renders the up/down buttons next to the input
    const upButton = inputs[IDX_ROT].parentElement!.querySelectorAll('button')[0];
    fireEvent.pointerDown(upButton);
    fireEvent.pointerUp(upButton);
    expect(rotateObjects).toHaveBeenCalledTimes(1);
    expect(rotateObjects).toHaveBeenCalledWith(['obj1'], 1);
  });

  it('scale field accepts multi-digit entry and commits once on blur', () => {
    const updateObject = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'], updateObject });
    render(<TransformSection />);
    const inputs = screen.getAllByRole('spinbutton');
    fireEvent.change(inputs[IDX_SCALE_X], { target: { value: '5' } });
    fireEvent.change(inputs[IDX_SCALE_X], { target: { value: '50' } });
    expect(inputs[IDX_SCALE_X]).toHaveProperty('value', '50');
    expect(updateObject).not.toHaveBeenCalled();
    fireEvent.blur(inputs[IDX_SCALE_X]);
    expect(updateObject).toHaveBeenCalledTimes(1);
    // 50% of W=50 anchored top_left → bounds 10..35
    expect(updateObject).toHaveBeenCalledWith('obj1', {
      bounds: { min: { x: 10, y: 20 }, max: { x: 35, y: 70 } },
    });
  });

  it('selection change discards a pending typed value', () => {
    const updateObject = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project: makeMultiProject(), selectedObjectIds: ['obj1'], updateObject });
    render(<TransformSection />);
    const inputs = screen.getAllByRole('spinbutton');
    fireEvent.change(inputs[IDX_X], { target: { value: '77' } });
    act(() => {
      useProjectStore.setState({ selectedObjectIds: ['obj2'] });
    });
    expect(inputs[IDX_X]).toHaveProperty('value', '100');
    fireEvent.blur(inputs[IDX_X]);
    expect(updateObject).not.toHaveBeenCalled();
  });
});

describe('TransformSection — mm/in toggle', () => {
  it('displays values in inches when display_unit is inches', () => {
    useAppStore.setState({ settings: makeAppSettings({ display_unit: 'inches' }) });
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'] });
    render(<TransformSection />);
    const inputs = screen.getAllByRole('spinbutton');
    // X=10mm → 10/25.4 ≈ 0.3937 in
    expect(Number(inputs[IDX_X].getAttribute('value') ?? inputs[IDX_X]?.nodeValue)).toBeCloseTo(0.3937, 3);
    // W=50mm → 50/25.4 ≈ 1.9685 in
    expect(Number(inputs[IDX_W].getAttribute('value') ?? inputs[IDX_W]?.nodeValue)).toBeCloseTo(1.9685, 3);
    // Unit label should show 'in'
    expect(screen.getAllByText('in').length).toBeGreaterThan(0);
  });

  it('input in inches converts back to mm for updateObject', () => {
    useAppStore.setState({ settings: makeAppSettings({ display_unit: 'inches' }) });
    const updateObject = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'], updateObject });
    render(<TransformSection />);
    const inputs = screen.getAllByRole('spinbutton');
    // Type 1 inch for X → should convert to 25.4mm
    // Current displayX in mm is 10 (top_left anchor). 1 inch = 25.4mm. dx = 25.4 - 10 = 15.4
    typeAndCommit(inputs[IDX_X], '1');
    expect(updateObject).toHaveBeenCalledWith('obj1', {
      bounds: { min: { x: 25.4, y: 20 }, max: { x: 75.4, y: 70 } },
    });
  });

  it('shows the mm | in switch with mm selected, and switches units', () => {
    useAppStore.setState({ settings: makeAppSettings({ display_unit: 'mm' }) });
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'] });
    render(<TransformSection />);
    expect(screen.getByRole('radio', { name: 'mm' })).toHaveAttribute('aria-checked', 'true');
    expect(screen.getByRole('radio', { name: 'in' })).toHaveAttribute('aria-checked', 'false');
    fireEvent.click(screen.getByRole('radio', { name: 'in' }));
    // Optimistic update sets display_unit directly in the store
    expect(useAppStore.getState().settings?.display_unit).toBe('inches');
  });
});

/**
 * Task 9 characterisation: the store calls, units, limits and gates of the
 * Transform fields, written against the markup before the restyle and kept
 * green through it. Controls are found by role and name only.
 */
describe('TransformSection — Task 9 characterisation', () => {
  const unitOption = (unit: 'mm' | 'in') => screen.getByRole('radio', { name: unit });

  it('W in inches with the aspect lock on converts to mm and scales H with it', () => {
    useAppStore.setState({ settings: makeAppSettings({ display_unit: 'inches' }) });
    const updateObject = vi.fn().mockResolvedValue(undefined);
    const project = makeProject();
    project.objects[0].lock_aspect_ratio = true;
    useProjectStore.setState({ project, selectedObjectIds: ['obj1'], updateObject });
    render(<TransformSection />);
    typeAndCommit(screen.getAllByRole('spinbutton')[IDX_W], '1');
    expect(updateObject).toHaveBeenCalledTimes(1);
    const { bounds } = updateObject.mock.calls[0][1];
    expect(bounds.min.x).toBeCloseTo(10);
    expect(bounds.min.y).toBeCloseTo(20);
    expect(bounds.max.x).toBeCloseTo(35.4);
    expect(bounds.max.y).toBeCloseTo(45.4);
  });

  it('W with the aspect lock off leaves H unchanged', () => {
    const updateObject = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'], updateObject });
    render(<TransformSection />);
    typeAndCommit(screen.getAllByRole('spinbutton')[IDX_W], '100');
    expect(updateObject).toHaveBeenCalledWith('obj1', {
      bounds: { min: { x: 10, y: 20 }, max: { x: 110, y: 70 } },
    });
  });

  it('H with the aspect lock on scales W with it; Enter commits', () => {
    const updateObject = vi.fn().mockResolvedValue(undefined);
    const project = makeProject();
    project.objects[0].lock_aspect_ratio = true;
    useProjectStore.setState({ project, selectedObjectIds: ['obj1'], updateObject });
    render(<TransformSection />);
    const h = screen.getAllByRole('spinbutton')[IDX_H];
    fireEvent.change(h, { target: { value: '25' } });
    fireEvent.keyDown(h, { key: 'Enter' });
    expect(updateObject).toHaveBeenCalledWith('obj1', {
      bounds: { min: { x: 10, y: 20 }, max: { x: 35, y: 45 } },
    });
  });

  it('Y in inches converts back to mm', () => {
    useAppStore.setState({ settings: makeAppSettings({ display_unit: 'inches' }) });
    const updateObject = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'], updateObject });
    render(<TransformSection />);
    typeAndCommit(screen.getAllByRole('spinbutton')[IDX_Y], '2');
    const { bounds } = updateObject.mock.calls[0][1];
    expect(bounds.min.y).toBeCloseTo(50.8);
    expect(bounds.max.y).toBeCloseTo(100.8);
    expect(bounds.min.x).toBeCloseTo(10);
  });

  it.each(['0', '-5'])('a W of %s is rejected and the field shows the committed width again', (value) => {
    const updateObject = vi.fn().mockResolvedValue(undefined);
    const updateObjectBoundsBatch = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'], updateObject, updateObjectBoundsBatch });
    render(<TransformSection />);
    const w = screen.getAllByRole('spinbutton')[IDX_W];
    typeAndCommit(w, value);
    expect(updateObject).not.toHaveBeenCalled();
    expect(updateObjectBoundsBatch).not.toHaveBeenCalled();
    expect(w).toHaveProperty('value', '50');
  });

  it('a scale of 0 % is rejected', () => {
    const updateObject = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'], updateObject });
    render(<TransformSection />);
    const sx = screen.getAllByRole('spinbutton')[IDX_SCALE_X];
    typeAndCommit(sx, '0');
    expect(updateObject).not.toHaveBeenCalled();
    expect(sx).toHaveProperty('value', '100');
  });

  it('rotation commits the difference from the current angle, without wrapping', () => {
    const rotateObjects = vi.fn().mockResolvedValue(undefined);
    const project = makeProject();
    const rad = (30 * Math.PI) / 180;
    project.objects[0].transform = { a: Math.cos(rad), b: Math.sin(rad), c: -Math.sin(rad), d: Math.cos(rad), tx: 0, ty: 0 };
    useProjectStore.setState({ project, selectedObjectIds: ['obj1'], rotateObjects });
    render(<TransformSection />);
    const rot = screen.getAllByRole('spinbutton')[IDX_ROT];
    expect(rot).toHaveProperty('value', '30');
    typeAndCommit(rot, '400');
    expect(rotateObjects).toHaveBeenLastCalledWith(['obj1'], 370);
  });

  it('keeps each field step and minimum in mm and in inches', () => {
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'] });
    const { unmount } = render(<TransformSection />);
    let inputs = screen.getAllByRole('spinbutton');
    expect(inputs.map((i) => i.getAttribute('step'))).toEqual(['0.1', '0.1', '0.1', '0.1', '1', '1', '1']);
    expect(inputs.map((i) => i.getAttribute('min'))).toEqual([null, null, '0.01', '0.01', '1', '1', null]);
    unmount();
    useAppStore.setState({ settings: makeAppSettings({ display_unit: 'inches' }) });
    render(<TransformSection />);
    inputs = screen.getAllByRole('spinbutton');
    expect(inputs.map((i) => i.getAttribute('step'))).toEqual(['0.005', '0.005', '0.005', '0.005', '1', '1', '1']);
    expect(inputs.map((i) => i.getAttribute('min'))).toEqual([null, null, '0.001', '0.001', '1', '1', null]);
  });

  it('a selection whose object is missing disables the fields and aspect locks but not the axis locks', () => {
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['missing'] });
    render(<TransformSection />);
    screen.getAllByRole('spinbutton').forEach((input) => expect(input).toBeDisabled());
    expect(screen.getByRole('button', { name: 'Center on Page' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Fit Selection' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Lock all transforms' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Lock aspect ratio' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Lock aspect ratio (SX / SY)' })).toBeDisabled();
    for (const name of ['Move', 'Size', 'Rotate', 'Shear']) {
      expect(screen.getByRole('button', { name })).toBeEnabled();
    }
  });

  it('Center on Page is disabled while a selected object is locked', () => {
    const project = makeProject();
    project.objects[0].locked = true;
    useProjectStore.setState({ project, selectedObjectIds: ['obj1'] });
    render(<TransformSection />);
    expect(screen.getByRole('button', { name: 'Center on Page' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Fit Selection' })).toBeEnabled();
  });

  it('the Size, Rotate and Shear locks write their own lock key', () => {
    const updateObjectTransformState = vi.fn().mockResolvedValue(true);
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'], updateObjectTransformState });
    render(<TransformSection />);
    fireEvent.click(screen.getByRole('button', { name: 'Size' }));
    fireEvent.click(screen.getByRole('button', { name: 'Rotate' }));
    fireEvent.click(screen.getByRole('button', { name: 'Shear' }));
    expect(updateObjectTransformState.mock.calls).toEqual([
      [['obj1'], { transformLockKey: 'size_enabled', transformEnabled: false }],
      [['obj1'], { transformLockKey: 'rotate_enabled', transformEnabled: false }],
      [['obj1'], { transformLockKey: 'shear_enabled', transformEnabled: false }],
    ]);
  });

  it('switching from inches to mm writes the app-wide display unit', () => {
    useAppStore.setState({ settings: makeAppSettings({ display_unit: 'inches' }) });
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'] });
    vi.mocked(invoke).mockClear();
    render(<TransformSection />);
    fireEvent.click(unitOption('mm'));
    expect(useAppStore.getState().settings?.display_unit).toBe('mm');
    expect(invoke).toHaveBeenCalledWith('update_app_settings', { displayUnit: 'mm' });
  });

  it('a failed unit save restores the old unit and says so', async () => {
    useAppStore.setState({ settings: makeAppSettings({ display_unit: 'mm' }) });
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'] });
    useNotificationStore.setState({ notifications: [] });
    vi.mocked(invoke).mockRejectedValueOnce(new Error('disk full'));
    render(<TransformSection />);
    await act(async () => { fireEvent.click(unitOption('in')); });
    expect(useAppStore.getState().settings?.display_unit).toBe('mm');
    const notifications = useNotificationStore.getState().notifications;
    expect(notifications[notifications.length - 1]?.message).toBe('Failed to save display unit');
  });
});

describe('TransformSection — Task 9 new structure', () => {
  it('the nine anchors are a radio group; arrow keys move and stop at the edges without nudging', async () => {
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'] });
    useAppStore.setState({ settings: makeAppSettings({ transform_anchor: 'top_left' }) });
    const nudgeObjects = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ nudgeObjects });
    const windowKeys = vi.fn();
    window.addEventListener('keydown', windowKeys);
    vi.mocked(invoke).mockClear();
    vi.mocked(invoke).mockResolvedValue(makeAppSettings({ transform_anchor: 'top_center' }));
    try {
      render(<TransformSection />);
      const group = screen.getByRole('radiogroup', { name: 'Reference point' });
      const radios = within(group).getAllByRole('radio');
      expect(radios).toHaveLength(9);
      expect(radios.map((r) => r.getAttribute('tabindex'))).toEqual(['0', '-1', '-1', '-1', '-1', '-1', '-1', '-1', '-1']);
      const topLeft = within(group).getByRole('radio', { name: 'Top left' });
      expect(topLeft).toHaveAttribute('aria-checked', 'true');

      await act(async () => { fireEvent.keyDown(topLeft, { key: 'ArrowLeft' }); });
      await act(async () => { fireEvent.keyDown(topLeft, { key: 'ArrowUp' }); });
      expect(invoke).not.toHaveBeenCalledWith('update_app_settings', expect.anything());

      await act(async () => { fireEvent.keyDown(topLeft, { key: 'ArrowRight' }); });
      expect(invoke).toHaveBeenCalledWith('update_app_settings', { transformAnchor: 'top_center' });
      const topCenter = within(group).getByRole('radio', { name: 'Top center' });
      expect(topCenter).toHaveAttribute('aria-checked', 'true');
      expect(document.activeElement).toBe(topCenter);
      expect(windowKeys).not.toHaveBeenCalled();
      expect(nudgeObjects).not.toHaveBeenCalled();
    } finally {
      window.removeEventListener('keydown', windowKeys);
      vi.mocked(invoke).mockReset();
      vi.mocked(invoke).mockImplementation((cmd: string) => (
        cmd === 'get_system_fonts' ? Promise.resolve(['Arial', 'Helvetica', 'Times New Roman']) : Promise.resolve(null)
      ));
    }
  });

  it('arrow keys on the unit switch do not reach the canvas nudge', () => {
    useAppStore.setState({ settings: makeAppSettings({ display_unit: 'mm' }) });
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'] });
    const windowKeys = vi.fn();
    window.addEventListener('keydown', windowKeys);
    try {
      render(<TransformSection />);
      const group = screen.getByRole('radiogroup', { name: 'Display Unit' });
      fireEvent.keyDown(within(group).getByRole('radio', { name: 'mm' }), { key: 'ArrowRight' });
      expect(useAppStore.getState().settings?.display_unit).toBe('inches');
      expect(windowKeys).not.toHaveBeenCalled();
    } finally {
      window.removeEventListener('keydown', windowKeys);
    }
  });

  it('the rotation field is named Rotation', () => {
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'] });
    render(<TransformSection />);
    expect(screen.getAllByRole('spinbutton')[IDX_ROT]).toHaveAccessibleName('Rotation');
  });

  it('Lock all names its next action and so carries no aria-pressed', () => {
    useProjectStore.setState({ project: makeProject(), selectedObjectIds: ['obj1'] });
    render(<TransformSection />);
    expect(screen.getByRole('button', { name: 'Lock all transforms' })).not.toHaveAttribute('aria-pressed');
  });
});
