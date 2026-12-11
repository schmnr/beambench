import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { act, render, screen, cleanup, fireEvent, waitFor } from '@testing-library/react';
import { MainToolbar } from '../MainToolbar';
import { Toast } from '../../shared/Toast';
import i18n from '../../../i18n';
import { CreationToolbar } from '../CreationToolbar';
import { useUndoStore } from '../../../stores/undoStore';
import { useProjectStore } from '../../../stores/projectStore';
import { useUiStore } from '../../../stores/uiStore';
import { useNotificationStore } from '../../../stores/notificationStore';
import { useMacroStore } from '../../../stores/macroStore';
import { useMachineStore } from '../../../stores/machineStore';
import { useCameraStore } from '../../../stores/cameraStore';
import { useAppStore } from '../../../stores/appStore';
import { makeAppSettings, makeLayer, makeMachineProfile, makeProject, makeProjectObject, makeTransformLocks } from '../../../test-utils/projectFixtures';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null) }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));
vi.mock('../../dialogs/DeviceSettingsDialog', () => ({
  DeviceSettingsDialog: ({ initialTab }: { initialTab?: string }) => (
    <div role="dialog">Machine setup {initialTab}</div>
  ),
}));

const initialUndoState = useUndoStore.getState();
const initialProjectState = useProjectStore.getState();
const initialUiState = useUiStore.getState();
const initialNotificationState = useNotificationStore.getState();
const initialMacroState = useMacroStore.getState();
const initialMachineState = useMachineStore.getState();
const initialCameraState = useCameraStore.getState();
const initialAppState = useAppStore.getState();

beforeEach(() => {
  useMacroStore.setState({ loadMacros: vi.fn().mockResolvedValue(undefined) });
});

afterEach(() => {
  cleanup();
  useUndoStore.setState(initialUndoState, true);
  useProjectStore.setState(initialProjectState, true);
  useUiStore.setState(initialUiState, true);
  useNotificationStore.setState(initialNotificationState, true);
  useMacroStore.setState(initialMacroState, true);
  useCameraStore.setState(initialCameraState, true);
  useMachineStore.setState(initialMachineState, true);
  useAppStore.setState(initialAppState, true);
});

describe('MainToolbar', () => {
  it('opens profile recovery without the web menu, as on macOS', () => {
    const onDismiss = vi.fn();
    render(<>
      <MainToolbar />
      <Toast notification={{
        id: 'missing-profile', type: 'error', createdAt: Date.now(),
        message: i18n.t('errors.no_active_machine_profile'),
      }} onDismiss={onDismiss} />
    </>);
    fireEvent.click(screen.getByRole('button', { name: i18n.t('dialog.machine_profile.title') }));
    expect(screen.getByRole('dialog').textContent).toContain('profiles');
    expect(onDismiss).toHaveBeenCalledWith('missing-profile');
  });

  it('renders file operation buttons', () => {
    render(<MainToolbar />);
    expect(screen.getByTitle('New')).toBeDefined();
    expect(screen.getByTitle('Open')).toBeDefined();
    expect(screen.getByTitle('Save')).toBeDefined();
    expect(screen.getByTitle('Undo')).toBeDefined();
    expect(screen.getByTitle('Redo')).toBeDefined();
  });

  it.each(['New', 'Open'])('%s asks about unsaved changes before replacing the project', async (title) => {
    const { useUnsavedGuardStore } = await import('../../../stores/unsavedGuardStore');
    const createProject = vi.fn();
    const openProject = vi.fn();
    useProjectStore.setState({ project: { ...makeProject(), dirty: true }, createProject, openProject });
    render(<MainToolbar />);

    fireEvent.click(screen.getByTitle(title));

    await waitFor(() => expect(useUnsavedGuardStore.getState().pendingAction).not.toBeNull());
    expect(createProject).not.toHaveBeenCalled();
    expect(openProject).not.toHaveBeenCalled();
    useUnsavedGuardStore.getState().clear();
  });

  it('starts Camera Overlay inactive and highlights it only when enabled', () => {
    useMachineStore.setState({ activeProfileId: 'profile-1', sessionState: 'disconnected' });
    const toggleOverlayVisible = vi.fn(() => {
      useCameraStore.setState((state) => ({ overlayVisible: !state.overlayVisible }));
    });
    useCameraStore.setState({ overlayVisible: false, toggleOverlayVisible });
    render(<MainToolbar />);

    const cameraOverlay = screen.getByTitle('Camera Overlay');
    expect(cameraOverlay.className).not.toContain('bg-bb-accent/15');

    fireEvent.click(cameraOverlay);
    expect(toggleOverlayVisible).toHaveBeenCalledOnce();
    expect(screen.getByTitle('Camera Overlay').className).toContain('bg-bb-accent/15');
  });

  it('disables the camera overlay with setup guidance until a profile is selected', () => {
    const toggleOverlayVisible = vi.fn();
    useMachineStore.setState({ activeProfileId: null });
    useCameraStore.setState({ overlayVisible: true, toggleOverlayVisible });
    render(<MainToolbar />);
    const button = screen.getByTitle('Select or create an active machine profile to choose a camera.');
    expect(button).toHaveProperty('disabled', true);
    fireEvent.click(button);
    expect(toggleOverlayVisible).not.toHaveBeenCalled();
    expect(button.className).not.toContain('bg-bb-accent/15');
    act(() => useMachineStore.setState({ activeProfileId: 'profile-1', sessionState: 'disconnected' }));
    fireEvent.click(screen.getByTitle('Camera Overlay'));
    expect(toggleOverlayVisible).toHaveBeenCalledOnce();
  });

  it('places the grid spacing menu between Grid and Snap and offers common sizes', () => {
    const updateSettings = vi.fn().mockResolvedValue(undefined);
    useAppStore.setState({
      settings: makeAppSettings({ display_unit: 'mm', grid_spacing_mm: 10 }),
      updateSettings,
    });
    useUiStore.setState({ gridSpacingMm: 10 });
    render(<MainToolbar />);

    const grid = screen.getByTitle('Grid');
    const spacing = screen.getByTestId('toolbar-grid-spacing-trigger');
    const snap = screen.getByTitle('Snap');

    expect(grid.compareDocumentPosition(spacing) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(spacing.compareDocumentPosition(snap) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();

    expect(spacing.textContent).toContain('10 mm');
    fireEvent.click(spacing);

    const input = screen.getByRole('spinbutton', { name: 'Grid spacing (mm)' });
    expect(input).toBeDefined();
    fireEvent.click(screen.getByRole('button', { name: 'Grid spacing: 5 mm' }));
    expect(useUiStore.getState().gridSpacingMm).toBe(5);
    expect(updateSettings).toHaveBeenCalledWith({ grid_spacing_mm: 5 });

    fireEvent.click(screen.getByRole('button', { name: 'Grid spacing: +1 mm' }));
    expect(useUiStore.getState().gridSpacingMm).toBe(6);
    expect(spacing.textContent).toContain('6 mm');

    fireEvent.change(input, { target: { value: '2.5' } });
    fireEvent.blur(input);
    expect(useUiStore.getState().gridSpacingMm).toBe(2.5);
    expect(updateSettings).toHaveBeenLastCalledWith({ grid_spacing_mm: 2.5 });
  });

  it('offers common inch presets when inches are the active display unit', () => {
    const updateSettings = vi.fn().mockResolvedValue(undefined);
    useAppStore.setState({
      settings: makeAppSettings({ display_unit: 'inches', grid_spacing_mm: 12.7 }),
      updateSettings,
    });
    useUiStore.setState({ gridSpacingMm: 12.7 });
    render(<MainToolbar />);

    fireEvent.click(screen.getByTestId('toolbar-grid-spacing-trigger'));
    fireEvent.click(screen.getByRole('button', { name: 'Grid spacing: 0.25 in' }));

    expect(useUiStore.getState().gridSpacingMm).toBeCloseTo(6.35);
    expect(updateSettings).toHaveBeenCalledWith({ grid_spacing_mm: 6.35 });
  });

  it('Import button uses the selected project layer', () => {
    const project = makeProject();
    const importFiles = vi.fn();
    useProjectStore.setState({
      project,
      selectedLayerId: project.layers[0].id,
      importFiles,
    });

    render(<MainToolbar />);
    fireEvent.click(screen.getByTitle('Import'));

    expect(importFiles).toHaveBeenCalledWith(project.layers[0].id);
  });

  it('keeps Fit Page as a direct viewport action and removes Fit Selection from the top toolbar', () => {
    useProjectStore.setState({ project: makeProject() });

    render(<MainToolbar />);
    expect(screen.getByTitle('Fit Page')).toBeTruthy();
    expect(screen.queryByTitle('Zoom to fit')).toBeNull();
    expect(screen.queryByTitle('Fit Selection')).toBeNull();
  });

  it('Undo disabled when canUndo false', () => {
    useUndoStore.setState({ canUndo: false });
    render(<MainToolbar />);
    const undoBtn = screen.getByTitle('Undo');
    expect(undoBtn.closest('button')?.disabled).toBe(true);
  });

  it('renders only mirror and dock actions directly on the Design toolbar', () => {
    render(<MainToolbar />);
    const settingsButton = screen.getByTitle('Device Settings');
    const flipHorizontalButton = screen.getByTitle('Flip Horizontal');
    expect(settingsButton.compareDocumentPosition(flipHorizontalButton) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(screen.getByTitle('Flip Vertical')).toBeDefined();
    expect(screen.getByTitle('Mirror Across Line')).toBeDefined();
    expect(screen.getByTitle('Dock')).toBeDefined();
    expect(screen.queryByTitle('Arrange')).toBeNull();
    expect(screen.queryByTitle('Group')).toBeNull();
    expect(screen.queryByTitle('Ungroup')).toBeNull();
    expect(screen.queryByTitle('Align Left')).toBeNull();
    expect(screen.queryByTitle('Make Same Width')).toBeNull();
  });

  it('keeps mirror and dock actions on the top toolbar only in Design mode', () => {
    const { rerender } = render(<MainToolbar />);
    expect(screen.getByTitle('Flip Horizontal')).toBeDefined();
    expect(screen.getByTitle('Flip Vertical')).toBeDefined();
    expect(screen.getByTitle('Mirror Across Line')).toBeDefined();
    expect(screen.getByTitle('Dock')).toBeDefined();

    act(() => useUiStore.setState({ workspaceMode: 'run' }));
    rerender(<MainToolbar />);

    expect(screen.queryByTitle('Flip Horizontal')).toBeNull();
    expect(screen.queryByTitle('Flip Vertical')).toBeNull();
    expect(screen.queryByTitle('Mirror Across Line')).toBeNull();
    expect(screen.queryByTitle('Dock')).toBeNull();
  });

  it('shows Laser Position on the top toolbar only in Run mode', () => {
    render(<MainToolbar />);
    expect(screen.queryByTitle('Laser Position')).toBeNull();

    fireEvent.click(screen.getByTestId('mode-run'));
    const laserPosition = screen.getByTitle('Laser Position');
    fireEvent.click(laserPosition);

    expect(useUiStore.getState().activeTool).toBe('laser_position');
    expect(laserPosition.className).toContain('bg-bb-accent/15');

    fireEvent.click(laserPosition);
    expect(useUiStore.getState().activeTool).toBe('select');

    fireEvent.click(screen.getByTitle('Laser Position'));
    expect(useUiStore.getState().activeTool).toBe('laser_position');

    fireEvent.click(screen.getByTestId('mode-design'));
    expect(screen.queryByTitle('Laser Position')).toBeNull();
    expect(useUiStore.getState().activeTool).toBe('select');
  });

  it('leaves Laser Position and macro buttons off the toolbar for a galvo', () => {
    useMachineStore.setState({
      activeProfileId: 'g3',
      profiles: [makeMachineProfile({ id: 'g3', galvo: { field_width_mm: 110, field_height_mm: 110 } as never })],
    });
    useMacroStore.setState({
      macros: [{ id: 'macro-1', name: 'Home All', description: '', commands: ['G28'], show_in_toolbar: true }],
    });
    render(<MainToolbar />);

    fireEvent.click(screen.getByTestId('mode-run'));
    expect(screen.queryByTitle('Laser Position')).toBeNull();
    expect(screen.queryByTitle('1. Home All')).toBeNull();
  });

  it('Mirror Across Line is disabled when normalized arrangement selection has fewer than two objects', () => {
    useProjectStore.setState({
      selectedObjectIds: ['guide', 'axis'],
      project: makeProject({
        layers: [
          { id: 'tool', name: 'Tool', entries: [], enabled: true, order_index: 0, color_tag: '#f60', visible: true, is_tool_layer: true },
          { id: 'normal', name: 'Normal', entries: [], enabled: true, order_index: 1, color_tag: '#000', visible: true, is_tool_layer: false },
        ],
        objects: [
          makeProjectObject({
            id: 'guide',
            layer_id: 'tool',
            data: { type: 'vector_path', path_data: 'M 0 0 L 0 10', closed: false, ruler_guide_axis: 'vertical' },
          }),
          makeProjectObject({
            id: 'axis',
            layer_id: 'normal',
            data: { type: 'vector_path', path_data: 'M 0 0 L 10 0', closed: false, ruler_guide_axis: null },
          }),
        ],
      }),
    });

    render(<MainToolbar />);
    expect(screen.getByTitle('Mirror Across Line').closest('button')?.disabled).toBe(true);
  });

  it('Mirror Across Line is enabled when a tool-layer line is selected as the axis', () => {
    useProjectStore.setState({
      selectedObjectIds: ['shape', 'tool-axis'],
      project: makeProject({
        layers: [
          makeLayer({ id: 'tool', is_tool_layer: true }),
          makeLayer({ id: 'normal' }),
        ],
        objects: [
          makeProjectObject({ id: 'shape', layer_id: 'normal' }),
          makeProjectObject({
            id: 'tool-axis',
            layer_id: 'tool',
            data: { type: 'vector_path', path_data: 'M 0 0 L 10 0', closed: false, ruler_guide_axis: null },
          }),
        ],
      }),
    });

    render(<MainToolbar />);
    expect(screen.getByTitle('Mirror Across Line').closest('button')?.disabled).toBe(false);
  });

  it('flip is blocked when position transform is locked', () => {
    useProjectStore.setState({
      selectedObjectIds: ['a'],
      project: makeProject({
        workspace: { bed_width_mm: 400, bed_height_mm: 400, origin: 'top_left' as const },
        objects: [makeProjectObject({
          id: 'a',
          transform_locks: makeTransformLocks({ move_enabled: false }),
        })],
        layers: [],
      }),
    });

    const pushSpy = vi.fn();
    useNotificationStore.setState({ push: pushSpy });
    const flipSpy = vi.fn();
    useProjectStore.setState({ flipObjects: flipSpy });

    render(<MainToolbar />);
    const flipBtn = screen.getByTitle('Flip Horizontal');
    fireEvent.click(flipBtn);

    expect(pushSpy).toHaveBeenCalledWith('Position is locked for the selection', 'warning');
    expect(flipSpy).not.toHaveBeenCalled();
  });

  it('flip buttons disabled when selected object is locked', () => {
    useProjectStore.setState({
      selectedObjectIds: ['a'],
      project: makeProject({
        objects: [makeProjectObject({ id: 'a', locked: true })],
        layers: [],
      }),
    });
    render(<MainToolbar />);
    expect(screen.getByTitle('Flip Horizontal').closest('button')?.disabled).toBe(true);
    expect(screen.getByTitle('Flip Vertical').closest('button')?.disabled).toBe(true);
  });

  it('flip button is disabled and flipObjects not called when object locked', () => {
    const flipSpy = vi.fn();
    useProjectStore.setState({
      selectedObjectIds: ['a'],
      flipObjects: flipSpy,
      project: makeProject({
        objects: [makeProjectObject({ id: 'a', locked: true })],
        layers: [],
      }),
    });
    render(<MainToolbar />);
    const btn = screen.getByTitle('Flip Horizontal').closest('button')!;
    expect(btn.disabled).toBe(true);
    fireEvent.click(btn);
    expect(flipSpy).not.toHaveBeenCalled();
  });

  it('does not duplicate Center on Page on the top toolbar', () => {
    render(<MainToolbar />);
    expect(screen.queryByTitle('Center on Page')).toBeNull();
  });

  it('loads toolbar macros on mount and gives each visible macro a numbered identity', async () => {
    const loadMacros = vi.fn().mockResolvedValue(undefined);
    const runMacro = vi.fn();

    useMacroStore.setState({
      macros: [
        { id: 'macro-1', name: 'Home All', description: 'Homes the machine', commands: ['G28'], show_in_toolbar: true },
        { id: 'macro-hidden', name: 'Hidden', description: '', commands: ['M5'], show_in_toolbar: false },
        { id: 'macro-2', name: 'Air Assist', description: '', commands: ['M8'], show_in_toolbar: true },
      ],
      loadMacros,
      runMacro,
    });

    render(<MainToolbar />);

    await waitFor(() => {
      expect(loadMacros).toHaveBeenCalledOnce();
      expect(screen.getByTitle('1. Home All').textContent).toBe('1');
      expect(screen.getByTitle('2. Air Assist').textContent).toBe('2');
    });

    expect(screen.queryByTitle(/Hidden/)).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: '2. Air Assist' }));
    expect(runMacro).toHaveBeenCalledWith('macro-2');
  });

});

describe('CreationToolbar', () => {
  it('uses a dedicated archive-style vector for the library launcher', () => {
    render(<CreationToolbar />);

    const libraryButton = screen.getByTitle('Library');
    expect(libraryButton.querySelector('[data-icon="library-archive"]')).not.toBeNull();
    expect(libraryButton.querySelector('[data-lucide="layout-grid"]')).toBeNull();
  });

  it('renders standalone tool buttons and shapes submenu', () => {
    render(<CreationToolbar />);
    // Standalone buttons always visible
    const standaloneLabels = ['Select', 'Draw', 'Node Edit', 'Trim', 'Tabs', 'Warp', 'Text', 'Measure'];
    for (const label of standaloneLabels) {
      expect(screen.getByTitle(label)).toBeDefined();
    }
    expect(screen.queryByTitle('Laser Position')).toBeNull();
    // Shapes submenu shows the last-used shape (default: Rectangle)
    expect(screen.getByTitle('Rectangle')).toBeDefined();
  });

  it('highlights active tool', () => {
    useUiStore.setState({ activeTool: 'rect' });
    render(<CreationToolbar />);
    // The shapes submenu button should be highlighted when a shape tool is active
    const rectBtn = screen.getByTitle('Rectangle');
    expect(rectBtn.className).toContain('bg-bb-accent/15');
    const selectBtn = screen.getByTitle('Select');
    expect(selectBtn.className).not.toContain('bg-bb-accent/15');
  });

  it('activates Warp as one contextual canvas tool', () => {
    render(<CreationToolbar />);

    fireEvent.click(screen.getByTitle('Warp'));

    expect(useUiStore.getState().activeTool).toBe('warp');
    expect(screen.getByTitle('Warp').className).toContain('bg-bb-accent/15');
  });
});
