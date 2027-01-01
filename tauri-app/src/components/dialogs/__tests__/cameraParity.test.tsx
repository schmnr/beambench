/**
 * Camera parity: every control, message and gate of the camera window, the
 * camera alignment dialog (both flows, galvo and gantry, the automatic
 * path) and the camera mapping (calibration) dialog must survive the stage 4
 * restyle with its name, handler and enabled state, and every machine or
 * camera call keeps its arguments. Queries use role, accessible name, label,
 * text or test id. Emphasis (the one teal button of a step) is read from the
 * solid accent class, as the existing camera dialog tests do.
 *
 * Dismissal, as recorded before the restyle:
 *   Camera window      Escape does nothing, backdrop closes, the X and Close close
 *   Camera alignment   Escape does nothing, backdrop closes, Close closes; none
 *                      of them while a galvo laser aligns itself or a pattern result saves
 *   Camera mapping     Escape does nothing, backdrop closes, Close closes
 */
import '@testing-library/jest-dom/vitest';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { renderDialog } from '../../../test-utils/renderDialog';
import { chooseOptionByValue } from '../../../test-utils/selectHelpers';
import { makeMachineProfile, makeProject } from '../../../test-utils/projectFixtures';
import { CameraWindow } from '../../machine/CameraWindow';
import { CameraCalibrationDialog } from '../CameraCalibrationDialog';
import { CameraAlignmentDialog, resetCameraAlignmentDraftsForTests } from '../CameraAlignmentDialog';
import { useCameraStore } from '../../../stores/cameraStore';
import { useMachineStore } from '../../../stores/machineStore';
import { useProjectStore } from '../../../stores/projectStore';
import { useUiStore } from '../../../stores/uiStore';
import { useAppStore } from '../../../stores/appStore';
import { machineService } from '../../../services/machineService';
import { cameraService } from '../../../services/cameraService';
import type { CameraAlignment, CameraDeviceInfo, CameraFrameHandle } from '../../../types/camera';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null) }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));
vi.mock('../../../services/machineService', () => ({
  machineService: { alignBslCamera: vi.fn() },
}));
vi.mock('../../../services/browserCameraCapture', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../../../services/browserCameraCapture')>()),
  disposeBrowserCameraSession: vi.fn(),
}));
vi.mock('../../../services/cameraFrameAsset', () => ({
  cameraFrameAssetUrl: (filePath: string) => `asset://${filePath}`,
}));

const initial = {
  camera: useCameraStore.getState(),
  machine: useMachineStore.getState(),
  project: useProjectStore.getState(),
  ui: useUiStore.getState(),
  app: useAppStore.getState(),
};

afterEach(() => {
  cleanup();
  resetCameraAlignmentDraftsForTests();
  act(() => {
    useCameraStore.setState(initial.camera, true);
    useMachineStore.setState(initial.machine, true);
    useProjectStore.setState(initial.project, true);
    useUiStore.setState(initial.ui, true);
    useAppStore.setState(initial.app, true);
  });
  vi.restoreAllMocks();
});

const isPrimary = (el: HTMLElement) => /(^|\s)bg-bb-accent(\s|$)/.test(el.className);
const button = (name: string | RegExp) => screen.getByRole<HTMLButtonElement>('button', { name });
const click = (name: string | RegExp) => fireEvent.click(button(name));
const pressEscape = () => {
  const target = (document.activeElement as HTMLElement | null) ?? document.body;
  fireEvent.keyDown(target, { key: 'Escape' });
  fireEvent.keyDown(screen.getByRole('dialog'), { key: 'Escape' });
};

/** The dialog named `name`. */
function dialogNamed(name: string): HTMLElement {
  return screen.getByRole('dialog', { name });
}

async function confirmReset(name: string) {
  await act(async () => {
    fireEvent.click(within(dialogNamed(name)).getByRole('button', { name }));
  });
}

/** The dimmed backdrop around a dialog: the shared frame's test id. */
function backdropOf(testId: string): HTMLElement {
  return screen.getByTestId(`${testId}-backdrop`);
}

const frame = (overrides: Partial<CameraFrameHandle> = {}): CameraFrameHandle => ({
  handle_id: 'frame-1', file_path: '/tmp/frame.png', captured_at: '2026-12-14T10:00:00Z',
  media_type: 'image/png', width_px: 200, height_px: 100, ...overrides,
} as CameraFrameHandle);

const solvedAlignment: CameraAlignment = {
  camera_id: 'cam-1',
  solved_at: '2026-03-20T12:00:00Z',
  transform: { scale: 1, rotation_deg: 0, translation_x: 0, translation_y: 0 },
  quality_score: 0.96,
  rmse_mm: 0.15,
} as CameraAlignment;

// ---------------------------------------------------------------------------
// Camera window
// ---------------------------------------------------------------------------

describe('Camera window parity', () => {
  const webcam: CameraDeviceInfo = {
    camera_id: 'cam-1', display_name: 'Desk webcam', backend_kind: 'mock_snapshot',
    available: true, width_px: 1920, height_px: 1080, status_text: 'Ready',
  };

  function setUp(state: Partial<ReturnType<typeof useCameraStore.getState>> = {}, profile = true) {
    const actions = {
      refreshDevices: vi.fn().mockResolvedValue(undefined),
      refreshOverlayState: vi.fn().mockResolvedValue(undefined),
      refreshCalibration: vi.fn().mockResolvedValue(undefined),
      refreshAlignment: vi.fn().mockResolvedValue(undefined),
      selectCamera: vi.fn().mockResolvedValue(undefined),
      captureFrame: vi.fn().mockResolvedValue(undefined),
      resetCalibration: vi.fn().mockResolvedValue(true),
      resetAlignment: vi.fn().mockResolvedValue(true),
    };
    const toggleCameraWindow = vi.fn();
    const machine = makeMachineProfile();
    useMachineStore.setState(profile
      ? { profiles: [machine], activeProfileId: machine.id }
      : { profiles: [], activeProfileId: null });
    useUiStore.setState({ toggleCameraWindow });
    useCameraStore.setState({
      devices: [], selectedCameraId: null, overlayState: null, calibration: null, alignment: null,
      loading: false, captureStage: 'idle', error: null, ...actions, ...state,
    });
    return { ...actions, toggleCameraWindow };
  }

  async function open() {
    const view = renderDialog(<CameraWindow />);
    await waitFor(() => expect(useCameraStore.getState().refreshAlignment).toHaveBeenCalled());
    return view;
  }

  it('is a dialog named Camera; Escape does nothing, the backdrop and the X close it', async () => {
    const { toggleCameraWindow } = setUp();
    await open();
    expect(dialogNamed('Camera')).toBeInTheDocument();

    pressEscape();
    expect(toggleCameraWindow).not.toHaveBeenCalled();

    fireEvent.click(within(screen.getByRole('dialog')).getByRole('heading', { name: 'Camera' }));
    expect(toggleCameraWindow).not.toHaveBeenCalled();
    fireEvent.click(backdropOf('camera-window'));
    expect(toggleCameraWindow).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    expect(toggleCameraWindow).toHaveBeenCalledTimes(2);
  });

  it('hydrates devices, overlay, mapping and alignment on open', async () => {
    const actions = setUp();
    await open();
    expect(actions.refreshDevices).toHaveBeenCalledTimes(1);
    expect(actions.refreshOverlayState).toHaveBeenCalledTimes(1);
    expect(actions.refreshCalibration).toHaveBeenCalledTimes(1);
    expect(actions.refreshAlignment).toHaveBeenCalledTimes(1);
  });

  it('with no camera: says so, Rescan works, Capture, Align and Reset stay disabled', async () => {
    const actions = setUp();
    await open();
    expect(screen.getByText('No cameras found')).toBeInTheDocument();
    const before = actions.refreshDevices.mock.calls.length;
    fireEvent.click(screen.getAllByRole('button', { name: 'Rescan Cameras' })[0]);
    expect(actions.refreshDevices).toHaveBeenCalledTimes(before + 1);
    expect(button('Capture New Image')).toBeDisabled();
    expect(button('Align Camera')).toBeDisabled();
    expect(button('Reset Alignment')).toBeDisabled();
    expect(screen.queryByRole('button', { name: 'Reset Mapping' })).toBeNull();
    expect(screen.queryByText('Capture an image before aligning the camera.')).toBeNull();
    expect(screen.queryByRole('button', { name: /live view/i })).toBeNull();
  });

  it('without a machine profile: explains it and disables the device choice', async () => {
    setUp({ devices: [webcam] }, false);
    await open();
    expect(screen.getByText('Select or create an active machine profile to choose a camera.')).toBeInTheDocument();
    expect(screen.getByRole('combobox', { name: /Device/ })).toBeDisabled();
    expect(screen.queryByRole('button', { name: 'Reload Camera State' })).toBeNull();
  });

  it('when camera access is denied: shows the device status and no live view', async () => {
    const denied = { ...webcam, backend_kind: 'native' as const, available: false, status_text: 'Camera access was denied' };
    setUp({ devices: [denied], selectedCameraId: 'cam-1' });
    await open();
    expect(screen.getByText('Camera access was denied')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /live view/i })).toBeNull();
  });

  it('with a native camera: shows the live view and its start button', async () => {
    const native = { ...webcam, backend_kind: 'native' as const };
    setUp({ devices: [native], selectedCameraId: 'cam-1' });
    await open();
    expect(button('Start live view')).toBeEnabled();
    expect(screen.getByText('Ready')).toBeInTheDocument();
  });

  it('chooses the camera from the Device list, including back to none', async () => {
    const actions = setUp({ devices: [webcam] });
    await open();
    expect(screen.getByText('Cameras available: 1')).toBeInTheDocument();
    const device = screen.getByRole('combobox', { name: /Device/ });
    expect(device).toBeEnabled();
    await pickDevice('cam-1');
    expect(actions.selectCamera).toHaveBeenCalledWith('cam-1');
    // The real store then selects it; picking the value already chosen is not a change.
    act(() => { useCameraStore.setState({ selectedCameraId: 'cam-1' }); });
    await pickDevice('');
    expect(actions.selectCamera).toHaveBeenLastCalledWith(null);
  });

  it('a busy store disables the Device list and the camera actions', async () => {
    setUp({ devices: [webcam], selectedCameraId: 'cam-1', loading: true });
    await open();
    expect(screen.getByRole('combobox', { name: /Device/ })).toBeDisabled();
    expect(button('Rescan Cameras')).toBeDisabled();
    expect(button('Align Camera')).toBeDisabled();
  });

  it('with a camera but no picture: Capture works, Align waits for a picture', async () => {
    const actions = setUp({ devices: [webcam], selectedCameraId: 'cam-1' });
    useProjectStore.setState({ project: makeProject() });
    await open();
    expect(screen.queryByText('Capture an image before aligning the camera.')).toBeNull();
    const hint = button('Align Camera').parentElement!;
    expect(hint.tabIndex).toBe(0);
    act(() => hint.focus());
    expect(await screen.findByRole('tooltip')).toHaveTextContent('Capture an image before aligning the camera.');
    act(() => hint.blur());
    fireEvent.mouseEnter(hint);
    expect(await screen.findByRole('tooltip')).toHaveTextContent('Capture an image before aligning the camera.');
    expect(button('Align Camera')).toBeDisabled();
    click('Capture New Image');
    expect(actions.captureFrame).toHaveBeenCalledWith(useProjectStore.getState().project?.workspace);
    click('Rescan Cameras');
    expect(actions.refreshDevices).toHaveBeenCalledTimes(2);
  });

  it('with a picture: Align Camera is the teal action and opens the alignment dialog', async () => {
    setUp({
      devices: [webcam], selectedCameraId: 'cam-1',
      overlayState: { selected_camera_id: 'cam-1', frame: frame(), calibration: null, alignment: null, overlay_ready: false },
    });
    await open();
    const align = button('Align Camera');
    expect(align).toBeEnabled();
    expect(isPrimary(align)).toBe(true);
    expect(screen.queryByText('Capture an image before aligning the camera.')).toBeNull();
    fireEvent.click(align);
    expect(dialogNamed('Camera Alignment')).toBeInTheDocument();
  });

  it('offers Reset Mapping only with a mapping and no alignment, and Reset Alignment with an alignment', async () => {
    const calibration = { camera_id: 'cam-1' } as never;
    const actions = setUp({ devices: [webcam], selectedCameraId: 'cam-1', calibration });
    await open();
    click('Reset Mapping');
    expect(actions.resetCalibration).not.toHaveBeenCalled();
    actions.resetCalibration.mockImplementationOnce(async () => {
      useCameraStore.setState({ calibration: null });
      return true;
    });
    await confirmReset('Reset Mapping');
    expect(screen.getByRole('group', { name: 'Advanced camera actions' })).toHaveFocus();
    expect(actions.resetCalibration).toHaveBeenCalledTimes(1);
    expect(button('Reset Alignment')).toBeDisabled();
    act(() => useCameraStore.setState({ alignment: solvedAlignment }));
    expect(screen.queryByRole('button', { name: 'Reset Mapping' })).toBeNull();
    click('Reset Alignment');
    expect(actions.resetAlignment).not.toHaveBeenCalled();
    await confirmReset('Reset Alignment');
    expect(actions.resetAlignment).toHaveBeenCalledTimes(1);
  });

  it('defaults to Cancel, restores focus, and drops stale reset prompts', async () => {
    const actions = setUp({ devices: [webcam], selectedCameraId: 'cam-1', alignment: solvedAlignment });
    await open();
    const trigger = button('Reset Alignment');
    fireEvent.click(trigger);
    const cancel = within(dialogNamed('Reset Alignment')).getByRole('button', { name: 'Cancel' });
    expect(cancel).toHaveFocus();
    fireEvent.click(cancel);
    expect(trigger).toHaveFocus();
    fireEvent.click(trigger);
    fireEvent.keyDown(document.activeElement!, { key: 'Escape' });
    expect(screen.queryByRole('dialog', { name: 'Reset Alignment' })).toBeNull();
    expect(trigger).toHaveFocus();
    fireEvent.click(trigger);
    act(() => useCameraStore.setState({ selectedCameraId: 'cam-2' }));
    expect(screen.queryByRole('dialog', { name: 'Reset Alignment' })).toBeNull();
    expect(actions.resetAlignment).not.toHaveBeenCalled();
  });

  it('centers icon-only camera actions with accessible names and keyboard tooltips', async () => {
    setUp({ devices: [webcam], selectedCameraId: 'cam-1' });
    await open();
    const group = screen.getByRole('group', { name: 'Advanced camera actions' });
    expect(group).toHaveClass('justify-center');
    for (const name of ['Adjust Overlay', 'Fit to Bed', 'Save Alignment', 'Align Camera', 'Reset Alignment']) {
      const action = within(group).getByRole('button', { name });
      expect(action.querySelector('svg')).not.toBeNull();
      expect(action.textContent).toBe('');
    }
    const reload = button('Rescan Cameras');
    expect(reload).toBeEnabled();
    fireEvent.focus(reload);
    expect(await screen.findByRole('tooltip')).toHaveTextContent('Rescan Cameras');
  });
});

async function pickDevice(value: string) {
  await chooseOptionByValue(/Device/, value);
}

// ---------------------------------------------------------------------------
// Camera mapping (calibration)
// ---------------------------------------------------------------------------

describe('Camera mapping parity', () => {
  const solvedCalibration = {
    camera_id: 'cam-1', image_width_px: 1920, image_height_px: 1080, solved_at: '2026-03-20T12:00:00Z',
    transform: { scale: 1.23456, rotation_deg: 0.5, translation_x: 1, translation_y: 2 },
    quality_score: 0.98, rmse_px: 0.25,
  };

  function setUp(state: Partial<ReturnType<typeof useCameraStore.getState>> = {}) {
    const actions = {
      solveCalibration: vi.fn().mockResolvedValue(solvedCalibration),
      saveCalibration: vi.fn().mockResolvedValue(undefined),
      resetCalibration: vi.fn().mockResolvedValue(true),
    };
    useCameraStore.setState({ overlayState: null, calibration: null, ...actions, ...state });
    return actions;
  }

  it('is a dialog named Camera Mapping; Escape does nothing, the backdrop and Close close it', () => {
    setUp();
    const onClose = vi.fn();
    renderDialog(<CameraCalibrationDialog cameraId="cam-1" onClose={onClose} />);
    expect(dialogNamed('Camera Mapping')).toBeInTheDocument();
    pressEscape();
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.click(screen.getByText(/At least three point pairs are required/));
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.click(backdropOf('camera-calibration-dialog'));
    expect(onClose).toHaveBeenCalledTimes(1);
    click('Close');
    expect(onClose).toHaveBeenCalledTimes(2);
  });

  it('without a photo: falls back to the saved or default frame size', () => {
    setUp();
    renderDialog(<CameraCalibrationDialog cameraId="cam-1" onClose={vi.fn()} />);
    expect(screen.getByText('Frame size: 1920 × 1080')).toBeInTheDocument();
    cleanup();
    setUp({ calibration: { ...solvedCalibration, image_width_px: 640, image_height_px: 480 } });
    renderDialog(<CameraCalibrationDialog cameraId="cam-1" onClose={vi.fn()} />);
    expect(screen.getByText('Frame size: 640 × 480')).toBeInTheDocument();
  });

  it('edits three points; Add Point adds a fourth with Remove on every point', () => {
    setUp();
    renderDialog(<CameraCalibrationDialog cameraId="cam-1" onClose={vi.fn()} />);
    for (const label of ['Image X', 'Image Y', 'Ref X', 'Ref Y']) expect(screen.getAllByLabelText(label)).toHaveLength(3);
    expect(screen.getAllByText(/^Point [123]$/)).toHaveLength(3);
    expect(screen.queryByRole('button', { name: 'Remove' })).toBeNull();
    click('Add Point');
    expect(screen.getAllByLabelText('Image X')).toHaveLength(4);
    expect(screen.getAllByRole('button', { name: 'Remove' })).toHaveLength(4);
    fireEvent.click(screen.getAllByRole('button', { name: 'Remove' })[3]);
    expect(screen.getAllByLabelText('Image X')).toHaveLength(3);
    expect(screen.queryByRole('button', { name: 'Remove' })).toBeNull();
  });

  it('solves with the photo size and the points, then saves and closes', async () => {
    const actions = setUp({
      overlayState: { selected_camera_id: 'cam-1', frame: frame({ width_px: 1280, height_px: 960 }), calibration: null, alignment: null, overlay_ready: true },
    });
    const onClose = vi.fn();
    renderDialog(<CameraCalibrationDialog cameraId="cam-1" onClose={onClose} />);
    expect(screen.getByText('Frame size: 1280 × 960')).toBeInTheDocument();
    const solve = button('Solve');
    expect(isPrimary(solve)).toBe(true);
    expect(solve).toBeEnabled();
    expect(button('Save Mapping')).toBeDisabled();
    expect(button('Reset Saved')).toBeDisabled();
    fireEvent.change(screen.getAllByLabelText('Ref X')[1], { target: { value: '55.5' } });
    fireEvent.click(solve);
    await screen.findByText('Quality: 98.0%');
    expect(actions.solveCalibration).toHaveBeenCalledWith('cam-1', {
      image_width_px: 1280,
      image_height_px: 960,
      points: [
        { image_x: 100, image_y: 100, reference_x: 10, reference_y: 10 },
        { image_x: 500, image_y: 100, reference_x: 55.5, reference_y: 10 },
        { image_x: 100, image_y: 500, reference_x: 10, reference_y: 50 },
      ],
    });
    expect(screen.getByText('RMSE: 0.250')).toBeInTheDocument();
    expect(screen.getByText('Scale: 1.23456')).toBeInTheDocument();
    expect(screen.getByText('Rotation: 0.500°')).toBeInTheDocument();
    expect(screen.getByText('Translation: 1.000, 2.000')).toBeInTheDocument();
    click('Save Mapping');
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
    expect(actions.saveCalibration).toHaveBeenCalledWith('cam-1', solvedCalibration);
  });

  it('a rejected save keeps the dialog and the result', async () => {
    const actions = setUp();
    actions.saveCalibration.mockRejectedValue(new Error('disk full'));
    const onClose = vi.fn();
    renderDialog(<CameraCalibrationDialog cameraId="cam-1" onClose={onClose} />);
    click('Solve');
    await screen.findByText(/^Quality:/);
    click('Save Mapping');
    await waitFor(() => expect(actions.saveCalibration).toHaveBeenCalled());
    expect(onClose).not.toHaveBeenCalled();
    expect(screen.getByText(/^Quality:/)).toBeInTheDocument();
  });

  it('Reset Saved resets a saved mapping and clears the result only when it worked', async () => {
    const actions = setUp({ calibration: solvedCalibration });
    renderDialog(<CameraCalibrationDialog cameraId="cam-1" onClose={vi.fn()} />);
    expect(screen.getByText(/^Quality:/)).toBeInTheDocument();
    expect(button('Save Mapping')).toBeEnabled();
    actions.resetCalibration.mockResolvedValueOnce(false);
    click('Reset Saved');
    await confirmReset('Reset Mapping');
    await waitFor(() => expect(actions.resetCalibration).toHaveBeenCalledTimes(1));
    expect(screen.getByText(/^Quality:/)).toBeInTheDocument();
    expect(button('Reset Saved')).toHaveFocus();
    click('Reset Saved');
    await confirmReset('Reset Mapping');
    await waitFor(() => expect(screen.queryByText(/^Quality:/)).toBeNull());
    expect(button('Save Mapping')).toBeDisabled();
  });
});

// ---------------------------------------------------------------------------
// Camera alignment
// ---------------------------------------------------------------------------

const beforeFrame = frame({ handle_id: 'frame-before', file_path: '/tmp/before.png', width_px: 1280, height_px: 960 });
const afterFrame = frame({ handle_id: 'frame-after', file_path: '/tmp/after.png', width_px: 1280, height_px: 960 });
const patternAlignment: CameraAlignment = {
  solved_at: '2026-12-11T12:00:00Z',
  transform: { scale: 0.3, rotation_deg: 0.5, translation_x: 2, translation_y: 3 },
  image_width_px: 1280,
  image_height_px: 960,
  rmse_mm: 0.254,
  quality_score: 0.97,
  source: 'pattern',
  pattern_fit: {
    lens: { kind: 'pinhole', focal_px: [600, 600], center_px: [640, 480], distortion: [0, 0, 0, 0, 0] },
    pose: { rotation: [0, 0, 0], translation_mm: [0, 0, 300] },
    measured_area_mm: [12, 18, 360, 250],
    typical_error_mm: 0.254,
    worst_error_mm: 1.27,
    point_count: 63,
  },
} as CameraAlignment;
const placedText = /The pattern is on the canvas as the Camera pattern layer/;
const gantry = makeMachineProfile({ id: 'gantry', firmware_type: 'grbl', bed_width_mm: 400, bed_height_mm: 300 });
const bsl = makeMachineProfile({ id: 'bsl', firmware_type: 'bsl', bed_width_mm: 170, bed_height_mm: 170, galvo: {} as never });

/** A camera whose pictures come out as the before, then the after picture. */
function setUpPattern(profile = gantry, overrides: Partial<ReturnType<typeof useCameraStore.getState>> = {}) {
  const frames = [beforeFrame, afterFrame];
  let later = 0;
  const captureFrame = vi.fn(async () => {
    const next = frames.shift() ?? { ...afterFrame, handle_id: `frame-later-${++later}` };
    useCameraStore.setState((state) => ({ captureStage: 'success', overlayState: { ...state.overlayState!, frame: next } }));
  });
  const saveAlignment = vi.fn().mockResolvedValue(undefined);
  useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id });
  useCameraStore.setState({
    selectedCameraId: 'cam-1',
    alignment: null,
    overlayState: {
      selected_camera_id: 'cam-1', calibration: null, alignment: null, overlay_ready: true,
      frame: { ...beforeFrame, handle_id: 'frame-old' },
    },
    captureFrame,
    saveAlignment,
    ...overrides,
  });
  const applyBackendProjectUpdate = vi.fn().mockResolvedValue(undefined);
  useProjectStore.setState({
    project: makeProject({ workspace: { bed_width_mm: 400, bed_height_mm: 300, origin: 'top_left' } }),
    applyBackendProjectUpdate,
  });
  const placed = { project: makeProject(), layer_id: 'pattern-layer', ring_count: 63 };
  const placePattern = vi.spyOn(cameraService, 'placePattern').mockResolvedValue(placed);
  const solvePattern = vi.spyOn(cameraService, 'solvePatternAlignment')
    .mockResolvedValue({ alignment: patternAlignment, pixels: [[125, 120], [300, 200]] });
  return { captureFrame, saveAlignment, applyBackendProjectUpdate, placePattern, solvePattern, placed };
}

const radio = (name: string) => screen.getByRole<HTMLButtonElement>('radio', { name });
const modeNames = () => within(screen.getByRole('radiogroup', { name: 'How to line up' }))
  .getAllByRole('radio').map((r) => r.textContent);
const currentStep = () => screen.getAllByText(/^\d\. (Prepare|Burn|Capture|Verify)$/)
  .filter((el) => el.getAttribute('aria-current') === 'step').map((el) => el.textContent);

async function place() {
  click('Add pattern to project');
  await screen.findByText(placedText);
  await waitFor(() => expect(button('Line up')).toBeEnabled());
}

describe('Camera alignment parity: shell and modes', () => {
  it('is a dialog named Camera Alignment; Escape does nothing, the backdrop and Close close it', () => {
    setUpPattern();
    const onClose = vi.fn();
    renderDialog(<CameraAlignmentDialog onClose={onClose} />);
    expect(dialogNamed('Camera Alignment')).toBeInTheDocument();
    pressEscape();
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.click(screen.getByText('Put a flat piece of cardboard or wood on the bed, at least this size.'));
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.click(backdropOf('camera-alignment-dialog'));
    expect(onClose).toHaveBeenCalledTimes(1);
    click('Close');
    expect(onClose).toHaveBeenCalledTimes(2);
  });

  it('a gantry gets two ways to line up, a flat galvo laser three; the pattern is first and chosen', () => {
    setUpPattern(gantry);
    renderDialog(<CameraAlignmentDialog onClose={vi.fn()} />);
    expect(modeNames()).toEqual(['Laser a pattern', 'Click points']);
    expect(radio('Laser a pattern')).toHaveAttribute('aria-checked', 'true');
    expect(radio('Click points')).toHaveAttribute('aria-checked', 'false');
    cleanup();
    setUpPattern(bsl);
    renderDialog(<CameraAlignmentDialog onClose={vi.fn()} />);
    expect(modeNames()).toEqual(['Laser a pattern', 'Click points', 'Align automatically']);
    fireEvent.click(radio('Click points'));
    expect(radio('Click points')).toHaveAttribute('aria-checked', 'true');
    expect(screen.getByText(/Choose a point layout/)).toBeInTheDocument();
    fireEvent.click(radio('Align automatically'));
    expect(screen.getByText('Automatic alignment')).toBeInTheDocument();
    fireEvent.click(radio('Laser a pattern'));
    expect(screen.getByRole('button', { name: 'Add pattern to project' })).toBeInTheDocument();
  });

  it('a rotary galvo laser gets no automatic mode', () => {
    setUpPattern(makeMachineProfile({ id: 'rot', firmware_type: 'bsl', rotary_enabled: true }));
    renderDialog(<CameraAlignmentDialog onClose={vi.fn()} />);
    expect(modeNames()).toEqual(['Laser a pattern', 'Click points']);
  });
});

describe('Camera alignment parity: Laser a pattern', () => {
  it('step 1 Prepare: sizes to the work area on a gantry, focus help open, Add pattern to project teal', () => {
    setUpPattern(gantry);
    renderDialog(<CameraAlignmentDialog onClose={vi.fn()} />);
    expect(currentStep()).toEqual(['1. Prepare']);
    expect(screen.getAllByText(/^\d\. (Prepare|Burn|Capture|Verify)$/).map((el) => el.textContent))
      .toEqual(['1. Prepare', '2. Burn', '3. Capture', '4. Verify']);
    expect(screen.getByText(/Focus the laser on the surface/).closest('details')).toHaveAttribute('open');
    expect(screen.getByLabelText('Width (mm)')).toHaveValue(400);
    expect(screen.getByLabelText('Height (mm)')).toHaveValue(300);
    const placeButton = button('Add pattern to project');
    expect(isPrimary(placeButton)).toBe(true);
    expect(placeButton).toBeEnabled();
    expect(screen.queryByRole('button', { name: 'Line up' })).toBeNull();
  });

  it('step 1 Prepare on a galvo: sizes to the field and converts inches', () => {
    setUpPattern(bsl);
    useAppStore.setState({ settings: { display_unit: 'inches' } as never });
    renderDialog(<CameraAlignmentDialog onClose={vi.fn()} />);
    expect(screen.getByLabelText('Width (in)')).toHaveValue(6.6929);
    expect(screen.getByLabelText('Height (in)')).toHaveValue(6.6929);
  });

  it('placing: everything waits, then step 2 Burn offers a teal Close and Line up', async () => {
    const { placePattern, captureFrame, applyBackendProjectUpdate, placed } = setUpPattern(gantry);
    let finishPlace!: (value: typeof placed) => void;
    placePattern.mockReturnValueOnce(new Promise((resolve) => { finishPlace = resolve; }));
    const onClose = vi.fn();
    renderDialog(<CameraAlignmentDialog onClose={onClose} />);
    fireEvent.change(screen.getByLabelText('Height (mm)'), { target: { value: '250' } });
    click('Add pattern to project');
    expect(button('Add pattern to project')).toBeDisabled();
    expect(screen.getByLabelText('Width (mm)')).toBeDisabled();
    expect(screen.getByLabelText('Height (mm)')).toBeDisabled();
    expect(radio('Click points')).toBeDisabled();
    expect(radio('Laser a pattern')).toBeDisabled();
    expect(placePattern).toHaveBeenCalledWith(400, 250, 'cam-1');

    await act(async () => finishPlace(placed));
    await screen.findByText(placedText);
    expect(applyBackendProjectUpdate).toHaveBeenCalledWith(placed.project, { selectedLayerId: 'pattern-layer' });
    await waitFor(() => expect(captureFrame).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(button('Line up')).toBeEnabled());
    expect(currentStep()).toEqual(['2. Burn']);
    expect(screen.getByText(/After the burn, leave the sheet in place/)).toBeInTheDocument();
    const closes = screen.getAllByRole('button', { name: 'Close' });
    const teal = closes.filter(isPrimary);
    expect(teal).toHaveLength(1);
    expect(isPrimary(button('Line up'))).toBe(false);
    expect(isPrimary(button('Add pattern to project'))).toBe(false);
    expect(screen.getByText('Add pattern to project', { selector: 'summary' })).toBeInTheDocument();
    fireEvent.click(teal[0]);
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it('step 2 Burn shows a placement notice as information, not an alert', async () => {
    const { placePattern, placed } = setUpPattern(gantry);
    placePattern.mockResolvedValue({ ...placed, notice: 'Set Start From to Absolute Coords.' });
    renderDialog(<CameraAlignmentDialog onClose={vi.fn()} />);
    await place();
    expect(screen.getByText('Set Start From to Absolute Coords.')).toBeInTheDocument();
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('a pattern that cannot be placed says why and takes no picture', async () => {
    const { placePattern, captureFrame } = setUpPattern(gantry);
    placePattern.mockRejectedValue('Enter a pattern width and height that fit on the work area.');
    renderDialog(<CameraAlignmentDialog onClose={vi.fn()} />);
    click('Add pattern to project');
    expect((await screen.findByRole('alert')).textContent).toBe('Enter a pattern width and height that fit on the work area.');
    expect(captureFrame).not.toHaveBeenCalled();
    expect(screen.queryByRole('button', { name: 'Line up' })).toBeNull();
    expect(button('Add pattern to project')).toBeEnabled();
  });

  it('step 3 Capture after reopening: Line up teal, laser-power reminder only on a galvo laser', async () => {
    setUpPattern(bsl);
    const first = renderDialog(<CameraAlignmentDialog onClose={vi.fn()} />);
    await place();
    expect(screen.queryByText(/clear the positioning dots/)).toBeNull();
    first.unmount();
    renderDialog(<CameraAlignmentDialog onClose={vi.fn()} />);
    expect(currentStep()).toEqual(['3. Capture']);
    expect(screen.getByText('Keep the sheet still. Line up takes a new photo of the burned pattern.')).toBeInTheDocument();
    expect(screen.getByText(/clear the positioning dots/)).toBeInTheDocument();
    expect(isPrimary(button('Line up'))).toBe(true);
    expect(isPrimary(button('Add pattern to project'))).toBe(false);
    expect(screen.getByText('Add pattern to project', { selector: 'summary' }).closest('details')).not.toHaveAttribute('open');
  });

  it('step 3 Capture with a pattern already on the canvas lines up without a before picture', async () => {
    const { solvePattern, placePattern } = setUpPattern(gantry);
    const layer = { ...makeProject().layers[0], id: 'pattern-layer', camera_pattern: { pitch_mm: 16, cols: 13, rows: 9 } };
    useProjectStore.setState({ project: makeProject({ layers: [layer], objects: [] }) });
    renderDialog(<CameraAlignmentDialog onClose={vi.fn()} />);
    expect(currentStep()).toEqual(['3. Capture']);
    click('Line up');
    await screen.findByText(/^Lined up from/);
    expect(solvePattern).toHaveBeenCalledWith('frame-before', null, 'cam-1');
    expect(placePattern).not.toHaveBeenCalled();
  });

  it('lining up: says so, disables the modes, then step 4 Verify shows the dots and the result', async () => {
    const { solvePattern, captureFrame } = setUpPattern(gantry);
    renderDialog(<CameraAlignmentDialog onClose={vi.fn()} />);
    await place();
    let finish!: () => void;
    solvePattern.mockReturnValueOnce(new Promise((resolve) => {
      finish = () => resolve({ alignment: patternAlignment, pixels: [[125, 120], [300, 200]] });
    }));
    click('Line up');
    expect(await screen.findByText('Lining up…')).toHaveAttribute('role', 'status');
    expect(radio('Click points')).toBeDisabled();
    expect(screen.queryByRole('button', { name: 'Add pattern to project' })).toBeNull();
    await act(async () => finish());
    await screen.findByText('Lined up from 63 rings. Typical error 0.25 mm, worst 1.27 mm.');
    expect(solvePattern).toHaveBeenCalledWith('frame-after', 'frame-before', 'cam-1');
    expect(captureFrame).toHaveBeenCalledTimes(2);
    expect(currentStep()).toEqual(['4. Verify']);
    expect(screen.getByText('Check that the dots sit inside the burned rings before saving.')).toBeInTheDocument();
    expect(screen.getByText('Outside the outlined area the picture is estimated.')).toBeInTheDocument();
    expect(screen.getByText('Standard lens measured from the pattern')).toBeInTheDocument();
    expect(document.querySelector('image')?.getAttribute('href')).toBe('asset:///tmp/after.png');
    expect(document.querySelectorAll('svg circle.fill-bb-accent')).toHaveLength(2);
    expect(isPrimary(button('Save'))).toBe(true);
    expect(button('Line up again')).toBeEnabled();
    expect(useCameraStore.getState().measuredArea).toEqual([12, 18, 360, 250]);
  });

  it('a failed capture shows the camera error and lines nothing up', async () => {
    const { solvePattern } = setUpPattern(gantry);
    renderDialog(<CameraAlignmentDialog onClose={vi.fn()} />);
    await place();
    useCameraStore.setState({
      captureFrame: vi.fn(async () => { useCameraStore.setState({ error: 'The camera did not answer.' }); }),
    });
    click('Line up');
    expect((await screen.findByRole('alert')).textContent).toBe('The camera did not answer.');
    expect(solvePattern).not.toHaveBeenCalled();
    expect(button('Line up')).toBeEnabled();
  });

  it('a failed line-up shows the service message and keeps the old alignment', async () => {
    const { solvePattern, saveAlignment } = setUpPattern(gantry, { alignment: solvedAlignment });
    solvePattern.mockRejectedValue(new Error('Only 12 rings were found.'));
    renderDialog(<CameraAlignmentDialog onClose={vi.fn()} />);
    await place();
    click('Line up');
    expect((await screen.findByRole('alert')).textContent).toBe('Only 12 rings were found.');
    expect(screen.queryByRole('button', { name: 'Save' })).toBeNull();
    expect(saveAlignment).not.toHaveBeenCalled();
    expect(useCameraStore.getState().alignment).toBe(solvedAlignment);
  });

  it('missing marks: Line up again, Mark rings manually, then pick, undo, cancel and solve on the same photo', async () => {
    const { solvePattern, captureFrame, saveAlignment } = setUpPattern(gantry);
    solvePattern
      .mockResolvedValueOnce({ found: 60, total: 63, centre: [640, 480] })
      .mockResolvedValueOnce({ found: 60, total: 63, centre: [640, 480] });
    renderDialog(<CameraAlignmentDialog onClose={vi.fn()} />);
    await place();
    click('Line up');
    expect((await screen.findByRole('alert')).textContent).toBe('Found 60 of 63 rings. The grid orientation is unclear. Check that the whole grid is evenly lit.');
    expect(isPrimary(button('Line up again'))).toBe(true);
    expect(screen.queryByRole('button', { name: 'Save' })).toBeNull();

    click('Mark rings manually');
    expect(screen.getByText(/Click only the three double rings in the central L/)).toBeInTheDocument();
    expect(screen.getByText('0 of 3 image points picked')).toBeInTheDocument();
    expect(isPrimary(button('Solve'))).toBe(true);
    expect(button('Solve')).toBeDisabled();
    expect(button('Undo')).toBeDisabled();
    expect(button('Cancel')).toBeEnabled();
    expect(button('Zoom out')).toBeEnabled();
    click('Zoom out');
    expect(button('Zoom in')).toBeEnabled();
    click('Zoom in');

    const pick = (i: number, x: number, y: number) => {
      const photo = button(`Point ${i}`);
      photo.getBoundingClientRect = () => ({ left: 10, top: 10, width: 320, height: 240 } as DOMRect);
      fireEvent.click(photo, { clientX: x + 10, clientY: y + 10, detail: 1 });
    };
    pick(1, 160, 120);
    expect(screen.getByText('1 of 3 image points picked')).toBeInTheDocument();
    expect(button('Undo')).toBeEnabled();
    click('Undo');
    expect(screen.getByText('0 of 3 image points picked')).toBeInTheDocument();
    pick(1, 160, 120);
    pick(2, 200, 120);
    pick(3, 160, 200);
    expect(button('Point 3')).toBeDisabled();
    expect(button('Solve')).toBeEnabled();
    click('Solve');
    expect((await screen.findByRole('alert')).textContent).toContain('Check the order');
    expect(solvePattern).toHaveBeenLastCalledWith('frame-after', 'frame-before', 'cam-1', [[640, 480], [680, 480], [640, 560]]);
    expect(captureFrame).toHaveBeenCalledTimes(2);
    expect(screen.getByText('0 of 3 image points picked')).toBeInTheDocument();

    click('Cancel');
    expect(screen.queryByRole('button', { name: 'Undo' })).toBeNull();
    expect(button('Mark rings manually')).toBeEnabled();
    click('Line up again');
    await screen.findByText(/^Lined up from/);
    expect(captureFrame).toHaveBeenCalledTimes(3);
    expect(saveAlignment).not.toHaveBeenCalled();
  });

  it('no grid centre: no manual marks offered', async () => {
    const { solvePattern } = setUpPattern(gantry);
    solvePattern.mockResolvedValueOnce({ found: 20, total: 63, centre: null });
    renderDialog(<CameraAlignmentDialog onClose={vi.fn()} />);
    await place();
    click('Line up');
    await screen.findByRole('alert');
    expect(screen.queryByRole('button', { name: 'Mark rings manually' })).toBeNull();
    expect(button('Line up again')).toBeEnabled();
  });

  it('step 4 Verify: Save saves once, removes the pattern layer, keeps the area and closes; nothing closes meanwhile', async () => {
    const { saveAlignment } = setUpPattern(gantry);
    let finishSave!: () => void;
    saveAlignment.mockReturnValueOnce(new Promise<void>((resolve) => { finishSave = resolve; }));
    const layer = { ...makeProject().layers[0], id: 'pattern-layer', camera_pattern: { pitch_mm: 16, cols: 13, rows: 9 } };
    const removeLayer = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project: makeProject({ layers: [layer], objects: [] }), removeLayer });
    const onClose = vi.fn();
    renderDialog(<CameraAlignmentDialog onClose={onClose} />);
    click('Line up');
    await screen.findByText(/^Lined up from/);
    click('Save');
    expect(button('Save')).toBeDisabled();
    expect(button('Line up again')).toBeDisabled();
    expect(radio('Click points')).toBeDisabled();
    const footerClose = screen.getAllByRole('button', { name: 'Close' });
    footerClose.forEach((b) => expect(b).toBeDisabled());
    fireEvent.click(backdropOf('camera-alignment-dialog'));
    click('Save');
    expect(onClose).not.toHaveBeenCalled();
    await act(async () => finishSave());
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
    expect(saveAlignment).toHaveBeenCalledTimes(1);
    expect(saveAlignment).toHaveBeenCalledWith(patternAlignment);
    expect(removeLayer).toHaveBeenCalledWith('pattern-layer');
    expect(useCameraStore.getState().measuredAreaLingers).toBe(true);
    useCameraStore.getState().endLingeringMeasuredArea();
  });

  it('step 4 Verify: Line up again takes a new picture and clears the shown area first', async () => {
    const { solvePattern, captureFrame } = setUpPattern(gantry);
    renderDialog(<CameraAlignmentDialog onClose={vi.fn()} />);
    await place();
    click('Line up');
    await screen.findByText(/^Lined up from/);
    click('Line up again');
    expect(useCameraStore.getState().measuredArea).toBeNull();
    await waitFor(() => expect(solvePattern).toHaveBeenCalledTimes(2));
    expect(captureFrame).toHaveBeenCalledTimes(3);
    expect(solvePattern).toHaveBeenLastCalledWith('frame-later-1', 'frame-before', 'cam-1');
    await screen.findByText(/^Lined up from/);
  });
});

describe('Camera alignment parity: Align automatically (galvo)', () => {
  function setUpBsl() {
    const adoptSavedAlignment = vi.fn().mockResolvedValue(undefined);
    const captureFrame = vi.fn().mockResolvedValue(undefined);
    const emergencyStop = vi.fn().mockResolvedValue(undefined);
    useCameraStore.setState({ adoptSavedAlignment, captureFrame });
    useMachineStore.setState({ profiles: [bsl], activeProfileId: bsl.id, emergencyStop });
    useProjectStore.setState({ project: makeProject() });
    return { adoptSavedAlignment, captureFrame, emergencyStop };
  }

  it('explains itself and runs the automatic alignment, takes the result over and a new picture', async () => {
    const { adoptSavedAlignment, captureFrame } = setUpBsl();
    vi.mocked(machineService.alignBslCamera).mockResolvedValue(solvedAlignment);
    const onClose = vi.fn();
    renderDialog(<CameraAlignmentDialog onClose={onClose} />);
    fireEvent.click(radio('Align automatically'));
    expect(screen.getByText(/draws a small outline with the positioning light/)).toBeInTheDocument();
    const run = button('Align automatically');
    expect(isPrimary(run)).toBe(true);
    fireEvent.click(run);
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
    expect(machineService.alignBslCamera).toHaveBeenCalledWith();
    expect(adoptSavedAlignment).toHaveBeenCalledWith(solvedAlignment);
    expect(captureFrame).toHaveBeenCalledWith(useProjectStore.getState().project?.workspace);
  });

  it('while running: Stop (not teal) stops the machine; nothing closes or switches mode', async () => {
    const { emergencyStop } = setUpBsl();
    let finish!: (a: CameraAlignment) => void;
    vi.mocked(machineService.alignBslCamera).mockReturnValue(new Promise((resolve) => { finish = resolve; }));
    const onClose = vi.fn();
    renderDialog(<CameraAlignmentDialog onClose={onClose} />);
    fireEvent.click(radio('Align automatically'));
    click('Align automatically');
    expect((await screen.findByText('Aligning…'))).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Align automatically' })).toBeNull();
    const stop = button('Stop');
    expect(isPrimary(stop)).toBe(false);
    screen.getAllByRole('button', { name: 'Close' }).forEach((b) => expect(b).toBeDisabled());
    expect(radio('Laser a pattern')).toBeDisabled();
    fireEvent.click(backdropOf('camera-alignment-dialog'));
    pressEscape();
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.click(stop);
    expect(emergencyStop).toHaveBeenCalledTimes(1);
    await act(async () => finish(solvedAlignment));
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  });

  it('a failure says why and offers the button again', async () => {
    const { adoptSavedAlignment } = setUpBsl();
    vi.mocked(machineService.alignBslCamera).mockRejectedValue('The camera did not see the framed outline.');
    const onClose = vi.fn();
    renderDialog(<CameraAlignmentDialog onClose={onClose} />);
    fireEvent.click(radio('Align automatically'));
    click('Align automatically');
    expect((await screen.findByRole('alert')).textContent).toContain('did not see the framed outline');
    expect(adoptSavedAlignment).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
    expect(button('Align automatically')).toBeEnabled();
  });
});

describe('Camera alignment parity: Click points', () => {
  function setUpPoints(withFrame = true, state: Partial<ReturnType<typeof useCameraStore.getState>> = {}) {
    const actions = {
      solveAlignment: vi.fn().mockResolvedValue(solvedAlignment),
      saveAlignment: vi.fn().mockResolvedValue(undefined),
      resetAlignment: vi.fn().mockResolvedValue(true),
    };
    useMachineStore.setState({ profiles: [gantry], activeProfileId: gantry.id });
    useProjectStore.setState({ project: makeProject({ workspace: { bed_width_mm: 400, bed_height_mm: 300, origin: 'top_left' } }) });
    useCameraStore.setState({
      selectedCameraId: 'cam-1',
      alignment: null,
      overlayState: withFrame
        ? { selected_camera_id: 'cam-1', frame: frame(), calibration: null, alignment: null, overlay_ready: false }
        : null,
      ...actions,
      ...state,
    });
    return actions;
  }

  function openPoints(onClose = vi.fn()) {
    renderDialog(<CameraAlignmentDialog onClose={onClose} />);
    fireEvent.click(radio('Click points'));
  }

  const rect = (el: HTMLElement) => vi.spyOn(el, 'getBoundingClientRect').mockReturnValue(new DOMRect(0, 0, 100, 50));

  it('shows help, progress, both layouts and nine point cards with radios', () => {
    setUpPoints();
    openPoints();
    expect(screen.getByText(/Choose a point layout/)).toBeInTheDocument();
    expect(screen.getByText('Point 1 of 9')).toBeInTheDocument();
    expect(screen.getAllByText('0 of 9 image points picked').length).toBeGreaterThan(0);
    const layout = screen.getByRole('group', { name: 'Calibration point layout' });
    expect(within(layout).getAllByRole('button').map((b) => b.textContent))
      .toEqual(['Quick setup (4 points)', 'Wide-angle setup (9 points, recommended)']);
    expect(isPrimary(button('Wide-angle setup (9 points, recommended)'))).toBe(true);
    expect(screen.getAllByRole('radio', { name: /^Point \d$/ })).toHaveLength(9);
    expect(screen.getAllByRole('button', { name: 'Remove' })).toHaveLength(9);
    for (const label of ['Camera X', 'Camera Y', 'Workspace X (mm)', 'Workspace Y (mm)']) {
      expect(screen.getAllByLabelText(label)).toHaveLength(9);
    }
    fireEvent.click(button('Quick setup (4 points)'));
    expect(screen.getAllByLabelText('Camera X')).toHaveLength(4);
    expect(screen.getByText('Point 1 of 4')).toBeInTheDocument();
    fireEvent.click(button('Wide-angle setup (9 points, recommended)'));
    expect(screen.getAllByLabelText('Camera X')).toHaveLength(9);
  });

  it('places marks on the photo, re-places one, and selects points from the bed reference', () => {
    setUpPoints();
    openPoints();
    expect(screen.getByText('Select point 1, then click the same physical mark in the camera image.')).toBeInTheDocument();
    const photo = button('Point 1');
    rect(photo);
    fireEvent.click(photo, { clientX: 50, clientY: 25 });
    expect(screen.getAllByLabelText('Camera X')[0]).toHaveValue(100);
    expect(screen.getAllByLabelText('Camera Y')[0]).toHaveValue(50);
    expect(screen.getByText('Point 2 of 9')).toBeInTheDocument();
    expect(screen.getAllByText('1 of 9 image points picked').length).toBeGreaterThan(0);

    // Choose point 1 again on the bed reference and put its mark somewhere else.
    expect(screen.getAllByRole('button', { name: /^Select bed point \d$/ })).toHaveLength(9);
    fireEvent.click(button('Select bed point 1'));
    expect(screen.getByText('Point 1 of 9')).toBeInTheDocument();
    expect(screen.getByRole('radio', { name: 'Point 1' })).toBeChecked();
    const again = button('Point 1');
    rect(again);
    fireEvent.click(again, { clientX: 20, clientY: 40 });
    expect(screen.getAllByLabelText('Camera X')[0]).toHaveValue(40);
    expect(screen.getAllByLabelText('Camera Y')[0]).toHaveValue(80);
    expect(screen.getAllByText('1 of 9 image points picked').length).toBeGreaterThan(0);

    fireEvent.click(screen.getByRole('radio', { name: 'Point 5' }));
    expect(screen.getByText('Point 5 of 9')).toBeInTheDocument();
    expect(screen.getByText('Bed reference')).toBeInTheDocument();
    expect(screen.getAllByText('Bed coordinate: X 200, Y 150 mm').length).toBeGreaterThan(0);
  });

  it('Actual pixels toggles a full-size photo', () => {
    setUpPoints();
    openPoints();
    const zoom = button('Actual pixels (1:1)');
    expect(zoom).toHaveAttribute('aria-pressed', 'false');
    fireEvent.click(zoom);
    expect(zoom).toHaveAttribute('aria-pressed', 'true');
    expect(button('Point 1').querySelector('img')?.style.width).toBe('200px');
    fireEvent.click(zoom);
    expect(zoom).toHaveAttribute('aria-pressed', 'false');
  });

  it('with a photo, Solve waits until every point is picked and lists what to fix', () => {
    setUpPoints();
    openPoints();
    expect(screen.getByText('Check these points before solving')).toBeInTheDocument();
    expect(screen.getByText('Pick every point in the current camera image (0 of 9 complete).')).toBeInTheDocument();
    expect(button('Solve')).toBeDisabled();
    expect(isPrimary(button('Solve'))).toBe(true);
    expect(button('Save Alignment')).toBeDisabled();
    expect(button('Reset Saved')).toBeDisabled();
    expect(screen.queryByRole('checkbox', { name: 'Check bed position' })).toBeNull();
  });

  it('without a photo, solves the default layout in canvas coordinates and saves', async () => {
    const actions = setUpPoints(false);
    const onClose = vi.fn();
    openPoints(onClose);
    expect(screen.queryByRole('button', { name: 'Point 1' })).toBeNull();
    expect(button('Solve')).toBeEnabled();
    click('Solve');
    await screen.findByText('Quality: 96.0%');
    const [input] = actions.solveAlignment.mock.calls[0];
    expect(actions.solveAlignment.mock.calls[0]).toHaveLength(1);
    expect(input.points).toHaveLength(9);
    expect(input.points[0]).toEqual({ camera_x: 10, camera_y: 10, workspace_x_mm: 40, workspace_y_mm: 30 });
    expect(screen.getByText(/^Good alignment/)).toBeInTheDocument();
    expect(screen.getByText('RMSE: 0.150 mm')).toBeInTheDocument();
    click('Save Alignment');
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
    expect(actions.saveAlignment).toHaveBeenCalledWith(solvedAlignment);
  });

  it('a flat galvo laser solves on its physical bed', async () => {
    const actions = setUpPoints(false);
    useMachineStore.setState({ profiles: [bsl], activeProfileId: bsl.id });
    openPoints();
    click('Solve');
    await waitFor(() => expect(actions.solveAlignment).toHaveBeenCalled());
    expect(actions.solveAlignment.mock.calls[0][1]).toBe(true);
  });

  it('Add Point and Remove change the cards; Enter moves to the next field', () => {
    setUpPoints(false);
    const onClose = vi.fn();
    openPoints(onClose);
    click('Add Point');
    expect(screen.getAllByLabelText('Camera X')).toHaveLength(10);
    fireEvent.click(screen.getAllByRole('button', { name: 'Remove' })[9]);
    expect(screen.getAllByLabelText('Camera X')).toHaveLength(9);
    const first = screen.getAllByLabelText('Camera X')[0];
    first.focus();
    fireEvent.keyDown(first, { key: 'Enter' });
    expect(document.activeElement).toBe(screen.getAllByLabelText('Camera Y')[0]);
    expect(onClose).not.toHaveBeenCalled();
  });

  it('shows the quality bands and a manual placement without accuracy', async () => {
    const actions = setUpPoints(false);
    openPoints();
    actions.solveAlignment.mockResolvedValueOnce({ ...solvedAlignment, quality_score: 0.8 });
    click('Solve');
    await screen.findByText(/^Review recommended/);
    actions.solveAlignment.mockResolvedValueOnce({ ...solvedAlignment, quality_score: 0.5 });
    click('Solve');
    await screen.findByText(/^Poor alignment/);
    cleanup();
    setUpPoints(false, { alignment: { ...solvedAlignment, source: 'manual_adjust', quality_score: 1, rmse_mm: 0 } });
    openPoints();
    expect(screen.getByText(/Alignment: Manual/i)).toBeInTheDocument();
    expect(screen.queryByText(/^Quality:/)).toBeNull();
    expect(screen.getByText('Scale: 1.00000')).toBeInTheDocument();
    expect(screen.getByText('Rotation: 0.000°')).toBeInTheDocument();
    expect(screen.getByText('Translation: 0.000, 0.000')).toBeInTheDocument();
  });

  it('Reset Saved resets a saved alignment and starts the points over only when it worked', async () => {
    const actions = setUpPoints(false, { alignment: solvedAlignment });
    openPoints();
    expect(button('Reset Saved')).toBeEnabled();
    click('Reset Saved');
    fireEvent.keyDown(document.activeElement!, { key: 'Escape' });
    expect(button('Reset Saved')).toHaveFocus();
    expect(actions.resetAlignment).not.toHaveBeenCalled();
    actions.resetAlignment.mockResolvedValueOnce(false);
    click('Reset Saved');
    await confirmReset('Reset Alignment');
    await waitFor(() => expect(actions.resetAlignment).toHaveBeenCalledTimes(1));
    expect(screen.getByText(/^Quality:/)).toBeInTheDocument();
    click('Reset Saved');
    await confirmReset('Reset Alignment');
    await waitFor(() => expect(screen.queryByText(/^Quality:/)).toBeNull());
    expect(button('Save Alignment')).toBeDisabled();
  });

  it('restores an unfinished draft and says so', () => {
    setUpPoints();
    const first = renderDialog(<CameraAlignmentDialog onClose={vi.fn()} />);
    fireEvent.click(radio('Click points'));
    const photo = button('Point 1');
    rect(photo);
    fireEvent.click(photo, { clientX: 50, clientY: 25 });
    first.unmount();
    renderDialog(<CameraAlignmentDialog onClose={vi.fn()} />);
    expect(radio('Click points')).toHaveAttribute('aria-checked', 'true');
    expect(screen.getByText('Your unfinished alignment for this camera image was restored.')).toBeInTheDocument();
    expect(screen.getAllByLabelText('Camera X')[0]).toHaveValue(100);
  });

  it('checks a bed position with a saved alignment without changing the points', () => {
    const alignment = { ...solvedAlignment, image_width_px: 200, image_height_px: 100 };
    const actions = setUpPoints(true, { alignment });
    openPoints();
    const check = screen.getByRole('checkbox', { name: 'Check bed position' });
    fireEvent.click(check);
    expect(screen.getByText('Click a reference mark to read its bed coordinates.')).toBeInTheDocument();
    expect(screen.queryByText('Bed reference')).toBeNull();
    expect(screen.queryByText('Check these points before solving')).toBeNull();
    const photo = button('Check bed position');
    rect(photo);
    fireEvent.click(photo, { clientX: 50, clientY: 25 });
    expect(screen.getByRole('status')).toHaveTextContent(/^Bed coordinate: X/);
    expect(screen.getAllByLabelText('Camera X')[0]).toHaveValue(20);
    fireEvent.click(check);
    expect(screen.queryByRole('status')).toBeNull();
    expect(actions.saveAlignment).not.toHaveBeenCalled();
  });
});

/**
 * The photos are where marks are put. Today a mark is placed with a click and
 * moved by choosing its point again and clicking elsewhere; pressing and
 * dragging over a photo neither places a mark nor moves the dialog. The frame
 * must keep it that way: its window drag starts only from the title bar.
 */
describe('Camera alignment parity: placing and moving marks in the shared frame', () => {
  const frameBox = () => {
    const section = screen.getByRole('dialog');
    return { left: section.style.left, top: section.style.top };
  };
  const drag = (el: HTMLElement) => {
    fireEvent.mouseDown(el, { button: 0, clientX: 20, clientY: 20 });
    fireEvent.mouseMove(document, { clientX: 140, clientY: 90 });
    fireEvent.mouseUp(document, { clientX: 140, clientY: 90 });
  };

  it('Click points: a drag over the photo changes nothing; a click places a mark and a second click moves it', () => {
    useMachineStore.setState({ profiles: [gantry], activeProfileId: gantry.id });
    useCameraStore.setState({
      selectedCameraId: 'cam-1', alignment: null,
      overlayState: { selected_camera_id: 'cam-1', frame: frame(), calibration: null, alignment: null, overlay_ready: false },
    });
    renderDialog(<CameraAlignmentDialog onClose={vi.fn()} />);
    fireEvent.click(radio('Click points'));
    const before = frameBox();
    const photo = button('Point 1');
    vi.spyOn(photo, 'getBoundingClientRect').mockReturnValue(new DOMRect(0, 0, 100, 50));
    drag(photo);
    expect(frameBox()).toEqual(before);
    expect(screen.getAllByText('0 of 9 image points picked').length).toBeGreaterThan(0);

    fireEvent.click(photo, { clientX: 50, clientY: 25 });
    expect(screen.getAllByLabelText('Camera X')[0]).toHaveValue(100);
    fireEvent.click(button('Select bed point 1'));
    const again = button('Point 1');
    vi.spyOn(again, 'getBoundingClientRect').mockReturnValue(new DOMRect(0, 0, 100, 50));
    fireEvent.click(again, { clientX: 75, clientY: 10 });
    expect(screen.getAllByLabelText('Camera X')[0]).toHaveValue(150);
    expect(screen.getAllByLabelText('Camera Y')[0]).toHaveValue(20);
    expect(screen.getAllByText('1 of 9 image points picked').length).toBeGreaterThan(0);
    expect(frameBox()).toEqual(before);

    // The title bar still moves the dialog.
    drag(screen.getByTestId('camera-alignment-dialog-drag-handle'));
    expect(frameBox()).not.toEqual(before);
  });

  it('Mark rings manually: a drag places nothing; clicks place marks, Undo takes the last back to be placed again', async () => {
    const { solvePattern } = setUpPattern(gantry);
    solvePattern.mockResolvedValueOnce({ found: 60, total: 63, centre: [640, 480] });
    renderDialog(<CameraAlignmentDialog onClose={vi.fn()} />);
    await place();
    click('Line up');
    await screen.findByRole('alert');
    click('Mark rings manually');
    const before = frameBox();
    const photo = button('Point 1');
    photo.getBoundingClientRect = () => ({ left: 10, top: 10, width: 320, height: 240 } as DOMRect);
    drag(photo);
    expect(frameBox()).toEqual(before);
    expect(screen.getByText('0 of 3 image points picked')).toBeInTheDocument();
    fireEvent.click(photo, { clientX: 170, clientY: 130, detail: 1 });
    expect(screen.getByText('1 of 3 image points picked')).toBeInTheDocument();
    expect(document.querySelectorAll('svg circle.fill-bb-accent')).toHaveLength(1);
    click('Undo');
    const second = button('Point 1');
    second.getBoundingClientRect = () => ({ left: 10, top: 10, width: 320, height: 240 } as DOMRect);
    fireEvent.click(second, { clientX: 200, clientY: 150, detail: 1 });
    expect(screen.getByText('1 of 3 image points picked')).toBeInTheDocument();
    expect(frameBox()).toEqual(before);
  });
});
