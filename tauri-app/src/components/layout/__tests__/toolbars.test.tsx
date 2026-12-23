import '@testing-library/jest-dom/vitest';
import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { act, render, screen, cleanup, fireEvent, waitFor, within } from '@testing-library/react';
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
import { useRemoteHostStore } from '../../../stores/remoteHostStore';
import { makeAppSettings, makeLayer, makeMachineProfile, makeMachineStatus, makeProject, makeProjectObject, makeTransformLocks } from '../../../test-utils/projectFixtures';
import { STATE_TONE_DOT_CLASS, STATE_TONE_TEXT_CLASS } from '../../machine/stateColors';
import { getEffectiveHotkey } from '../../../commands/commandRegistry';
import { formatHotkeyLabel } from '../../../commands/hotkeyLabel';
import { APP_COMMANDS } from '../../../commands/appCommandIds';
import { isMacPlatform } from '../../../utils/platform';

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
const initialRemoteState = useRemoteHostStore.getState();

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
  useRemoteHostStore.setState(initialRemoteState, true);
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
    expect(screen.getByRole('button', { name: 'New' })).toBeDefined();
    expect(screen.getByRole('button', { name: 'Open' })).toBeDefined();
    expect(screen.getByRole('button', { name: 'Save' })).toBeDefined();
    expect(screen.getByRole('button', { name: 'Undo' })).toBeDefined();
    expect(screen.getByRole('button', { name: 'Redo' })).toBeDefined();
  });

  it.each(['New', 'Open'])('%s asks about unsaved changes before replacing the project', async (title) => {
    const { useUnsavedGuardStore } = await import('../../../stores/unsavedGuardStore');
    const createProject = vi.fn();
    const openProject = vi.fn();
    useProjectStore.setState({ project: { ...makeProject(), dirty: true }, createProject, openProject });
    render(<MainToolbar />);

    fireEvent.click(screen.getByRole('button', { name: title }));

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

    const cameraOverlay = screen.getByRole('button', { name: 'Camera Overlay' });
    expect(cameraOverlay.className).not.toContain('bg-bb-accent/15');

    fireEvent.click(cameraOverlay);
    expect(toggleOverlayVisible).toHaveBeenCalledOnce();
    expect(screen.getByRole('button', { name: 'Camera Overlay' }).className).toContain('bg-bb-accent/15');
  });

  it('disables the camera overlay with setup guidance until a profile is selected', () => {
    const toggleOverlayVisible = vi.fn();
    useMachineStore.setState({ activeProfileId: null });
    useCameraStore.setState({ overlayVisible: true, toggleOverlayVisible });
    render(<MainToolbar />);
    // The capture button beside it gives the same guidance.
    const [button] = screen.getAllByRole('button', { name: 'Select or create an active machine profile to choose a camera.' });
    expect(button).toHaveProperty('disabled', true);
    fireEvent.click(button);
    expect(toggleOverlayVisible).not.toHaveBeenCalled();
    expect(button.className).not.toContain('bg-bb-accent/15');
    act(() => useMachineStore.setState({ activeProfileId: 'profile-1', sessionState: 'disconnected' }));
    fireEvent.click(screen.getByRole('button', { name: 'Camera Overlay' }));
    expect(toggleOverlayVisible).toHaveBeenCalledOnce();
  });

  describe('camera capture button', () => {
    const button = () => screen.getByTestId('toolbar-camera-capture') as HTMLButtonElement;
    const captureFrame = vi.fn().mockResolvedValue(undefined);
    beforeEach(() => {
      captureFrame.mockClear();
      useMachineStore.setState({ activeProfileId: 'profile-1', sessionState: 'disconnected' });
      useCameraStore.setState({ selectedCameraId: 'cam-1', captureFrame });
    });

    it.each(['design', 'run'] as const)('takes a new picture in %s mode and leaves the view alone', (workspaceMode) => {
      useUiStore.setState({ workspaceMode, zoom: 137, viewportOffset: { x: 12, y: 34 } });
      render(<MainToolbar />);
      expect(button().getAttribute('aria-label')).toBe('Capture New Image');
      fireEvent.click(button());
      expect(captureFrame).toHaveBeenCalledOnce();
      expect(useUiStore.getState()).toMatchObject({ workspaceMode, zoom: 137, viewportOffset: { x: 12, y: 34 } });
    });

    it('shows progress and ignores clicks while a picture is taken', () => {
      useCameraStore.setState({ loading: true, captureStage: 'opening' });
      render(<MainToolbar />);
      expect(button().getAttribute('aria-label')).toBe('Opening camera…');
      expect(button().getAttribute('aria-busy')).toBe('true');
      expect(button().querySelector('[data-testid="button-spinner"]')).not.toBeNull();
      fireEvent.click(button());
      expect(captureFrame).not.toHaveBeenCalled();
    });

    it('is ready to try again after a failed capture', () => {
      useCameraStore.setState({ loading: false, captureStage: 'error', error: 'Camera not found' });
      render(<MainToolbar />);
      expect(button().getAttribute('aria-label')).toBe('Capture New Image');
      fireEvent.click(button());
      expect(captureFrame).toHaveBeenCalledOnce();
    });

    it('waits while autofocus uses the camera', () => {
      useCameraStore.setState({ focusRun: new AbortController().signal });
      render(<MainToolbar />);
      expect(button().disabled).toBe(true);
      expect(button().title).toBe("Autofocus is using the camera. Try again when it's done.");
    });

    it('stays available while a job runs', () => {
      useMachineStore.setState({ sessionState: 'running' });
      render(<MainToolbar />);
      fireEvent.click(button());
      expect(captureFrame).toHaveBeenCalledOnce();
    });

    it('opens the camera panel when no camera is chosen', () => {
      const showPanel = vi.fn();
      useUiStore.setState({ showPanel });
      useCameraStore.setState({ selectedCameraId: null });
      render(<MainToolbar />);
      expect(button().getAttribute('aria-label')).toBe('Choose camera');
      fireEvent.click(button());
      expect(showPanel).toHaveBeenCalledWith('camera');
      expect(captureFrame).not.toHaveBeenCalled();
    });

    it('is disabled without a machine profile or while a remote host is used', () => {
      useMachineStore.setState({ activeProfileId: null });
      const { unmount } = render(<MainToolbar />);
      expect(button().disabled).toBe(true);
      unmount();
      useMachineStore.setState({ activeProfileId: 'profile-1' });
      useRemoteHostStore.setState({ enabled: true });
      render(<MainToolbar />);
      expect(button().disabled).toBe(true);
      expect(button().title).toBe('Use the Laser panel to control the remote host.');
    });
  });

  it('places the grid spacing menu between Grid and Snap and offers common sizes', () => {
    const updateSettings = vi.fn().mockResolvedValue(undefined);
    useAppStore.setState({
      settings: makeAppSettings({ display_unit: 'mm', grid_spacing_mm: 10 }),
      updateSettings,
    });
    useUiStore.setState({ gridSpacingMm: 10 });
    render(<MainToolbar />);

    const grid = screen.getByRole('button', { name: 'Grid' });
    const spacing = screen.getByTestId('toolbar-grid-spacing-trigger');
    const snap = screen.getByRole('button', { name: 'Snap' });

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

  it('shows the inch size the canvas uses when the saved spacing is a metric one', () => {
    useAppStore.setState({ settings: makeAppSettings({ display_unit: 'inches', grid_spacing_mm: 10 }) });
    useUiStore.setState({ gridSpacingMm: 10 });
    render(<MainToolbar />);

    expect(screen.getByTestId('toolbar-grid-spacing-trigger').textContent).toContain('0.5 in');
  });

  it('keeps small inch sizes and leaves the saved spacing alone until it is edited', () => {
    const updateSettings = vi.fn().mockResolvedValue(undefined);
    useAppStore.setState({ settings: makeAppSettings({ display_unit: 'inches', grid_spacing_mm: 10 }), updateSettings });
    useUiStore.setState({ gridSpacingMm: 10 });
    render(<MainToolbar />);
    const trigger = screen.getByTestId('toolbar-grid-spacing-trigger');
    fireEvent.click(trigger);
    const input = screen.getByRole('spinbutton', { name: 'Grid spacing (in)' });

    // Passing through the field is not an edit.
    fireEvent.focus(input);
    fireEvent.blur(input);
    expect(updateSettings).not.toHaveBeenCalled();

    fireEvent.change(input, { target: { value: '0.03125' } });
    fireEvent.blur(input);
    expect(trigger.textContent).toContain('0.03125 in');
    expect(useUiStore.getState().gridSpacingMm).toBeCloseTo(0.79375, 8);

    // Minus from the smallest preset stops at a size the grid can use.
    fireEvent.click(screen.getByRole('button', { name: 'Grid spacing: 0.05 in' }));
    const minus = screen.getByRole('button', { name: 'Grid spacing: −0.05 in' });
    fireEvent.click(minus);
    expect(trigger.textContent).toContain('0.005 in');
    expect(minus.matches(':disabled')).toBe(true);
  });

  it('keeps the grid spacing popover tab order and its typed-value commit rules', () => {
    const updateSettings = vi.fn().mockResolvedValue(undefined);
    useAppStore.setState({
      settings: makeAppSettings({ display_unit: 'mm', grid_spacing_mm: 10 }),
      updateSettings,
    });
    useUiStore.setState({ gridSpacingMm: 10 });
    render(<MainToolbar />);
    const open = () => fireEvent.click(screen.getByTestId('toolbar-grid-spacing-trigger'));
    open();

    // Tab order: minus, the field, plus, then the presets; nothing else takes a tab stop.
    const popover = screen.getByRole('dialog', { name: 'Grid spacing' });
    const stops = Array.from(popover.querySelectorAll<HTMLElement>('button, input'))
      .filter((el) => !(el as HTMLButtonElement).disabled && el.tabIndex >= 0)
      .map((el) => el.getAttribute('aria-label'));
    expect(stops).toEqual([
      'Grid spacing: −1 mm',
      'Grid spacing (mm)',
      'Grid spacing: +1 mm',
      'Grid spacing: 1 mm',
      'Grid spacing: 2.5 mm',
      'Grid spacing: 5 mm',
      'Grid spacing: 10 mm',
      'Grid spacing: 25 mm',
    ]);

    // Blur commits what was typed.
    let input = screen.getByRole('spinbutton', { name: 'Grid spacing (mm)' });
    input.focus();
    fireEvent.change(input, { target: { value: '3' } });
    expect(useUiStore.getState().gridSpacingMm).toBe(10);
    fireEvent.blur(input);
    expect(useUiStore.getState().gridSpacingMm).toBe(3);

    // Enter commits too (it leaves the field).
    input.focus();
    fireEvent.change(input, { target: { value: '4' } });
    fireEvent.keyDown(input, { key: 'Enter' });
    expect(useUiStore.getState().gridSpacingMm).toBe(4);
    expect(updateSettings).toHaveBeenLastCalledWith({ grid_spacing_mm: 4 });

    // Escape closes the popover and returns focus to the trigger. As before this task, leaving the
    // field that way still commits what was typed (focus moving away blurs the field first).
    input.focus();
    fireEvent.change(input, { target: { value: '7' } });
    fireEvent.keyDown(input, { key: 'Escape' });
    expect(screen.queryByRole('dialog', { name: 'Grid spacing' })).toBeNull();
    expect(document.activeElement).toBe(screen.getByTestId('toolbar-grid-spacing-trigger'));
    expect(useUiStore.getState().gridSpacingMm).toBe(7);
    open();
    input = screen.getByRole('spinbutton', { name: 'Grid spacing (mm)' });
    expect(input).toHaveValue(7);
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
    fireEvent.click(screen.getByRole('button', { name: 'Import' }));

    expect(importFiles).toHaveBeenCalledWith(project.layers[0].id);
  });

  it('keeps Fit Page as a direct viewport action and removes Fit Selection from the top toolbar', () => {
    useProjectStore.setState({ project: makeProject() });

    render(<MainToolbar />);
    expect(screen.getByRole('button', { name: 'Fit Page' })).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Zoom to fit' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Fit Selection' })).toBeNull();
  });

  it('Undo disabled when canUndo false', () => {
    useUndoStore.setState({ canUndo: false });
    render(<MainToolbar />);
    const undoBtn = screen.getByRole('button', { name: 'Undo' });
    expect(undoBtn.closest('button')?.disabled).toBe(true);
  });

  it('renders only mirror and dock actions directly on the Design toolbar', () => {
    render(<MainToolbar />);
    const settingsButton = screen.getByRole('button', { name: 'Device Settings' });
    const flipHorizontalButton = screen.getByRole('button', { name: 'Flip Horizontal' });
    expect(settingsButton.compareDocumentPosition(flipHorizontalButton) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Flip Vertical' })).toBeDefined();
    expect(screen.getByRole('button', { name: 'Mirror Across Line' })).toBeDefined();
    expect(screen.getByRole('button', { name: 'Dock' })).toBeDefined();
    expect(screen.queryByRole('button', { name: 'Arrange' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Group' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Ungroup' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Align Left' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Make Same Width' })).toBeNull();
  });

  it('keeps mirror and dock actions on the top toolbar only in Design mode', () => {
    const { rerender } = render(<MainToolbar />);
    expect(screen.getByRole('button', { name: 'Flip Horizontal' })).toBeDefined();
    expect(screen.getByRole('button', { name: 'Flip Vertical' })).toBeDefined();
    expect(screen.getByRole('button', { name: 'Mirror Across Line' })).toBeDefined();
    expect(screen.getByRole('button', { name: 'Dock' })).toBeDefined();

    act(() => useUiStore.setState({ workspaceMode: 'run' }));
    rerender(<MainToolbar />);

    expect(screen.queryByRole('button', { name: 'Flip Horizontal' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Flip Vertical' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Mirror Across Line' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Dock' })).toBeNull();
  });

  it('shows Laser Position on the top toolbar only in Run mode', () => {
    render(<MainToolbar />);
    expect(screen.queryByRole('button', { name: 'Laser Position' })).toBeNull();

    fireEvent.click(screen.getByTestId('mode-run'));
    const laserPosition = screen.getByRole('button', { name: 'Laser Position' });
    fireEvent.click(laserPosition);

    expect(useUiStore.getState().activeTool).toBe('laser_position');
    expect(laserPosition.className).toContain('bg-bb-accent/15');

    fireEvent.click(laserPosition);
    expect(useUiStore.getState().activeTool).toBe('select');

    fireEvent.click(screen.getByRole('button', { name: 'Laser Position' }));
    expect(useUiStore.getState().activeTool).toBe('laser_position');

    fireEvent.click(screen.getByTestId('mode-design'));
    expect(screen.queryByRole('button', { name: 'Laser Position' })).toBeNull();
    expect(useUiStore.getState().activeTool).toBe('select');
  });

  it('leaves Laser Position and macro buttons off the toolbar for a galvo', () => {
    useMachineStore.setState({
      activeProfileId: 'bsl',
      profiles: [makeMachineProfile({ id: 'bsl', galvo: { field_width_mm: 110, field_height_mm: 110 } as never })],
    });
    useMacroStore.setState({
      macros: [{ id: 'macro-1', name: 'Home All', description: '', commands: ['G28'], show_in_toolbar: true }],
    });
    render(<MainToolbar />);

    fireEvent.click(screen.getByTestId('mode-run'));
    expect(screen.queryByRole('button', { name: 'Laser Position' })).toBeNull();
    expect(screen.queryByRole('button', { name: '1. Home All' })).toBeNull();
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
    expect(screen.getByRole('button', { name: 'Mirror Across Line' }).closest('button')?.disabled).toBe(true);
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
    expect(screen.getByRole('button', { name: 'Mirror Across Line' }).closest('button')?.disabled).toBe(false);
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
    const flipBtn = screen.getByRole('button', { name: 'Flip Horizontal' });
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
    expect(screen.getByRole('button', { name: 'Flip Horizontal' }).closest('button')?.disabled).toBe(true);
    expect(screen.getByRole('button', { name: 'Flip Vertical' }).closest('button')?.disabled).toBe(true);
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
    const btn = screen.getByRole('button', { name: 'Flip Horizontal' }).closest('button')!;
    expect(btn.disabled).toBe(true);
    fireEvent.click(btn);
    expect(flipSpy).not.toHaveBeenCalled();
  });

  it('does not duplicate Center on Page on the top toolbar', () => {
    render(<MainToolbar />);
    expect(screen.queryByRole('button', { name: 'Center on Page' })).toBeNull();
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
      expect(screen.getByRole('button', { name: '1. Home All' }).textContent).toBe('1');
      expect(screen.getByRole('button', { name: '2. Air Assist' }).textContent).toBe('2');
    });

    // Only the two toolbar macros get a button: none is named after, or tagged with, the hidden one.
    expect(screen.queryByRole('button', { name: /Hidden/ })).toBeNull();
    expect(screen.queryByTestId('toolbar-macro-macro-hidden')).toBeNull();
    expect(screen.getAllByRole('button', { name: /^\d+\. / })).toHaveLength(2);
    fireEvent.click(screen.getByRole('button', { name: '2. Air Assist' }));
    expect(runMacro).toHaveBeenCalledWith('macro-2');
  });

  it.each([
    ['disconnected', null, 'neutral'],
    ['connecting', null, 'busy'],
    ['ready', 'idle', 'ready'],
    ['running', 'run', 'running'],
    ['ready', 'jog', 'running'],
    ['ready', 'home', 'running'],
    ['ready', 'hold', 'paused'],
    ['running', 'door', 'paused'],
    ['ready', 'alarm', 'alarm'],
    ['error', null, 'alarm'],
  ] as const)('colours the connection pill dot for session %s / run %s as %s', (sessionState, runState, tone) => {
    useMachineStore.setState({
      sessionState,
      machineStatus: runState ? makeMachineStatus({ run_state: runState }) : null,
    });
    render(<MainToolbar />);

    const dot = screen.getByTestId('connection-dot');
    for (const part of STATE_TONE_DOT_CLASS[tone].split(' ')) {
      expect(dot.classList.contains(part)).toBe(true);
    }
  });

  it.each([
    ['ready', 'alarm', 'alarm'],
    ['error', null, 'alarm'],
    ['ready', 'hold', 'paused'],
    ['paused', null, 'paused'],
  ] as const)('gives the connection pill label the state colour for session %s / run %s (%s)', (sessionState, runState, tone) => {
    useMachineStore.setState({
      sessionState,
      machineStatus: runState ? makeMachineStatus({ run_state: runState }) : null,
    });
    render(<MainToolbar />);
    const label = screen.getByTestId('connection-pill-label');
    expect(label.className.split(/\s+/)).toContain(STATE_TONE_TEXT_CLASS[tone]);
    // The pill itself stays neutral.
    expect(screen.getByTestId('connection-pill').className).toContain('bg-bb-surface-2');
  });

  it.each([
    ['disconnected', null],
    ['connecting', null],
    ['ready', 'idle'],
    ['running', 'run'],
  ] as const)('keeps the neutral pill label text for session %s / run %s', (sessionState, runState) => {
    useMachineStore.setState({
      sessionState,
      machineStatus: runState ? makeMachineStatus({ run_state: runState }) : null,
    });
    render(<MainToolbar />);
    const label = screen.getByTestId('connection-pill-label').className.split(/\s+/);
    expect(label).not.toContain(STATE_TONE_TEXT_CLASS.alarm);
    expect(label).not.toContain(STATE_TONE_TEXT_CLASS.paused);
    expect(label).not.toContain(STATE_TONE_TEXT_CLASS.ready);
    expect(label).not.toContain(STATE_TONE_TEXT_CLASS.running);
  });

  it.each([
    ['jog', 'Jog'],
    ['home', 'Home'],
    ['run', 'Run'],
    ['check', 'Check'],
  ] as const)('names the run state on the pill while a ready machine moves (%s), so the label agrees with the teal dot', (runState, word) => {
    useMachineStore.setState({ sessionState: 'ready', machineStatus: makeMachineStatus({ run_state: runState }) });
    render(<MainToolbar />);
    expect(screen.getByTestId('connection-pill').getAttribute('data-tone')).toBe('running');
    expect(screen.getByTestId('connection-pill-label').textContent).toBe(word);
  });

  it('keeps the session word on the pill while a ready machine is idle', () => {
    useMachineStore.setState({ sessionState: 'ready', machineStatus: makeMachineStatus({ run_state: 'idle' }) });
    render(<MainToolbar />);
    expect(screen.getByTestId('connection-pill-label').textContent).toBe('Ready');
  });

  it('keeps the running sweep off while a ready machine only jogs or homes', () => {
    useMachineStore.setState({ sessionState: 'ready', machineStatus: makeMachineStatus({ run_state: 'jog' }) });
    render(<MainToolbar />);
    expect(screen.queryByTestId('running-sweep')).toBeNull();
  });

  it('raises the active side of the Design | Run switch above its track in both themes', () => {
    render(<MainToolbar />);
    const design = screen.getByTestId('mode-design').className.split(/\s+/);
    const run = screen.getByTestId('mode-run').className.split(/\s+/);
    expect(design).toContain('bg-bb-raised');
    expect(design).not.toContain('bg-bb-surface-3');
    expect(run).toContain('hover:bg-bb-raised/50');
    expect(run).toContain('hover:text-bb-text');
  });

  it('shows the running sweep under the top bar only while a job runs', () => {
    useMachineStore.setState({ sessionState: 'ready', machineStatus: makeMachineStatus({ run_state: 'idle' }) });
    const { rerender } = render(<MainToolbar />);
    expect(screen.queryByTestId('running-sweep')).toBeNull();

    act(() => useMachineStore.setState({ sessionState: 'running', machineStatus: makeMachineStatus({ run_state: 'run' }) }));
    rerender(<MainToolbar />);
    const sweep = screen.getByTestId('running-sweep');
    expect(sweep.getAttribute('aria-hidden')).toBe('true');
    expect(sweep.className).toContain('motion-reduce:hidden');

    act(() => useMachineStore.setState({ sessionState: 'running', machineStatus: makeMachineStatus({ run_state: 'hold' }) }));
    rerender(<MainToolbar />);
    expect(screen.getByTestId('connection-pill-label').textContent).toContain('Hold');
    expect(screen.queryByTestId('running-sweep')).toBeNull();
  });

  it('keeps the emergency Stop as the only solid red control in the top bar', () => {
    useMachineStore.setState({ sessionState: 'alarm', machineStatus: makeMachineStatus({ run_state: 'alarm' }) });
    const { container } = render(<MainToolbar />);

    // The alarm state dot is red too, but it is an indicator, not a control.
    const solidRed = Array.from(container.querySelectorAll<HTMLElement>('button, [role="button"]'))
      .filter((el) => el.classList.contains('bg-bb-error'));
    expect(solidRed).toEqual([screen.getByTestId('toolbar-emergency-stop')]);
  });

  it('explains the mode switch and connection pill with app tooltips instead of native titles', () => {
    render(<MainToolbar />);

    for (const id of ['mode-design', 'mode-run', 'connection-pill']) {
      expect(screen.getByTestId(id).hasAttribute('title')).toBe(false);
    }
    fireEvent.focus(screen.getByTestId('mode-run'));
    expect(screen.getByRole('tooltip').textContent).toBe(i18n.t('toolbars.main.mode_run_hint'));
    fireEvent.blur(screen.getByTestId('mode-run'));

    fireEvent.focus(screen.getByTestId('connection-pill'));
    expect(screen.getByRole('tooltip').textContent).toBe(i18n.t('toolbars.main.mode_run_hint'));
  });

  it('shows the keyboard shortcut in the tooltip of buttons that run a registered command', () => {
    useUndoStore.setState({ canUndo: true });
    render(<MainToolbar />);

    const spec = getEffectiveHotkey(APP_COMMANDS.EDIT_UNDO, {});
    expect(spec).toBeTruthy();
    fireEvent.focus(screen.getByRole('button', { name: 'Undo' }));
    expect(screen.getByRole('tooltip').textContent).toContain(formatHotkeyLabel(spec!, isMacPlatform()));
  });

});

describe('CreationToolbar', () => {
  it('uses the squares library glyph for the library launcher', () => {
    render(<CreationToolbar />);

    const libraryButton = screen.getByRole('button', { name: 'Library' });
    expect(libraryButton.querySelector('[data-icon="library"]')).not.toBeNull();
  });

  it('renders standalone tool buttons and shapes submenu', () => {
    render(<CreationToolbar />);
    // Standalone buttons always visible
    const standaloneLabels = ['Select', 'Draw', 'Node Edit', 'Trim', 'Tabs', 'Warp', 'Text', 'Measure'];
    for (const label of standaloneLabels) {
      expect(screen.getByRole('button', { name: label })).toBeDefined();
    }
    expect(screen.queryByRole('button', { name: 'Laser Position' })).toBeNull();
    // Shapes submenu shows the last-used shape (default: Rectangle)
    expect(screen.getByRole('button', { name: 'Rectangle' })).toBeDefined();
  });

  it('highlights active tool', () => {
    useUiStore.setState({ activeTool: 'rect' });
    render(<CreationToolbar />);
    // The shapes submenu button is pressed when a shape tool is active
    expect(screen.getByRole('button', { name: 'Rectangle' })).toHaveAttribute('aria-pressed', 'true');
    expect(screen.getByRole('button', { name: 'Select' })).toHaveAttribute('aria-pressed', 'false');
  });

  it('activates Warp as one contextual canvas tool', () => {
    render(<CreationToolbar />);

    fireEvent.click(screen.getByRole('button', { name: 'Warp' }));

    expect(useUiStore.getState().activeTool).toBe('warp');
    expect(screen.getByRole('button', { name: 'Warp' })).toHaveAttribute('aria-pressed', 'true');
  });

  it('each tool arms the same tool id as before, and only the armed tool is pressed', () => {
    render(<CreationToolbar />);
    const expected: Array<[string, string]> = [
      ['Select', 'select'], ['Draw', 'line'], ['Text', 'text'], ['Node Edit', 'node'],
      ['Trim', 'trim'], ['Tabs', 'tabs'], ['Warp', 'warp'], ['Measure', 'measure'],
    ];
    for (const [name, tool] of expected) {
      fireEvent.click(screen.getByRole('button', { name }));
      expect(useUiStore.getState().activeTool, name).toBe(tool);
      const pressed = screen.getAllByRole('button', { pressed: true }).map((b) => b.getAttribute('aria-label'));
      expect(pressed, name).toEqual([name]);
    }
  });

  it('the Library button toggles the drawer and reports it through aria-pressed', () => {
    render(<CreationToolbar />);
    const library = screen.getByRole('button', { name: 'Library' });
    expect(library).toHaveAttribute('aria-pressed', 'false');
    fireEvent.click(library);
    expect(useUiStore.getState().libraryDrawerOpen).toBe(true);
    expect(library).toHaveAttribute('aria-pressed', 'true');
  });

  it('each shape in the flyout arms the same tool as before', () => {
    render(<CreationToolbar />);
    const expected: Array<[string, string, string]> = [
      ['Rectangle', 'rect', 'rect'], ['Ellipse', 'ellipse', 'ellipse'], ['Triangle', 'triangle', 'polygon'],
      ['Pentagon', 'pentagon', 'polygon'], ['Polygon', 'polygon', 'polygon'], ['Octagon', 'octagon', 'polygon'],
      ['Star', 'star', 'star'], ['Dual Star', 'dual_star', 'star'],
    ];
    for (const [name, subTool, tool] of expected) {
      fireEvent.click(screen.getByTestId('shape-flyout-mark'));
      fireEvent.click(within(screen.getByRole('menu')).getByRole('menuitemradio', { name }));
      expect(useUiStore.getState().lastShapeSubTool, name).toBe(subTool);
      expect(useUiStore.getState().activeTool, name).toBe(tool);
      // The trigger takes the armed shape's name and is pressed.
      expect(screen.getByRole('button', { name, pressed: true })).toHaveAttribute('aria-haspopup', 'menu');
    }
  });

  it('the shape trigger opens from the keyboard and arms a shape', () => {
    render(<CreationToolbar />);
    const trigger = screen.getByRole('button', { name: 'Rectangle' });
    fireEvent.keyDown(trigger, { key: 'ArrowRight' });
    expect(document.activeElement).toBe(screen.getByRole('menuitemradio', { name: 'Rectangle' }));
    fireEvent.keyDown(document.activeElement!, { key: 'ArrowDown' });
    fireEvent.keyDown(document.activeElement!, { key: 'Enter' });
    expect(useUiStore.getState().activeTool).toBe('ellipse');
    expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Ellipse' }));
  });

  it('tool tooltips show the command shortcut', () => {
    render(<CreationToolbar />);
    for (const [name, commandId] of [['Select', APP_COMMANDS.TOOLS_SELECT], ['Draw', APP_COMMANDS.TOOLS_LINE], ['Rectangle', APP_COMMANDS.TOOLS_RECTANGLE]] as const) {
      const spec = getEffectiveHotkey(commandId, {});
      expect(spec, name).toBeTruthy();
      const btn = screen.getByRole('button', { name });
      fireEvent.focus(btn);
      expect(screen.getByRole('tooltip').textContent, name).toContain(formatHotkeyLabel(spec!, isMacPlatform()));
      fireEvent.blur(btn);
    }
  });

  it('rail icons are 20 px two-tone glyphs; flyout rows stay 16 px outline', () => {
    render(<CreationToolbar />);
    for (const name of ['Library', 'Select', 'Draw', 'Rectangle', 'Text', 'Node Edit', 'Trim', 'Tabs', 'Warp', 'Measure']) {
      const svg = screen.getByRole('button', { name }).querySelector('svg');
      expect(svg?.getAttribute('width'), name).toBe('20');
      // Two-tone: the glyph carries a faint filled tone.
      expect(svg?.querySelector('[opacity="0.2"]'), name).not.toBeNull();
    }
    fireEvent.click(screen.getByTestId('shape-flyout-mark'));
    for (const row of within(screen.getByRole('menu')).getAllByRole('menuitemradio')) {
      const svg = row.querySelector('svg');
      expect(svg?.getAttribute('width')).toBe('16');
      expect(svg?.querySelector('[opacity="0.2"]')).toBeNull();
    }
  });

  it('the Dual Star rail icon is two-tone too', () => {
    useUiStore.setState({ lastShapeSubTool: 'dual_star' });
    render(<CreationToolbar />);
    const svg = screen.getByRole('button', { name: 'Dual Star' }).querySelector('svg');
    expect(svg?.getAttribute('width')).toBe('20');
    expect(svg?.querySelector('[opacity="0.2"]')).not.toBeNull();
  });
});
