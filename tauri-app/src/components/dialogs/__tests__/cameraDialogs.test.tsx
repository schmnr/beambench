import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { CameraCalibrationDialog } from '../CameraCalibrationDialog';
import {
  CameraAlignmentDialog,
  resetCameraAlignmentDraftsForTests,
} from '../CameraAlignmentDialog';
import { useCameraStore } from '../../../stores/cameraStore';
import { useProjectStore } from '../../../stores/projectStore';
import { useMachineStore } from '../../../stores/machineStore';
import { makeMachineProfile, makeProject, makeProjectObject } from '../../../test-utils/projectFixtures';
import type { CameraAlignment } from '../../../types/camera';
import { machineService } from '../../../services/machineService';
import { cameraService } from '../../../services/cameraService';
import { useAppStore } from '../../../stores/appStore';
import type { AppSettings } from '../../../types/commands';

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

const initialCameraState = useCameraStore.getState();
const initialMachineState = useMachineStore.getState();
const initialProjectState = useProjectStore.getState();
const initialAppState = useAppStore.getState();

const solvedCalibration = {
  camera_id: 'cam-1',
  image_width_px: 1920,
  image_height_px: 1080,
  solved_at: '2026-03-20T12:00:00Z',
  transform: {
    scale: 1,
    rotation_deg: 0,
    translation_x: 0,
    translation_y: 0,
  },
  quality_score: 0.98,
  rmse_px: 0.25,
};

const solvedAlignment = {
  camera_id: 'cam-1',
  solved_at: '2026-03-20T12:00:00Z',
  transform: {
    scale: 1,
    rotation_deg: 0,
    translation_x: 0,
    translation_y: 0,
  },
  quality_score: 0.96,
  rmse_mm: 0.15,
};

afterEach(() => {
  cleanup();
  resetCameraAlignmentDraftsForTests();
  useCameraStore.setState(initialCameraState, true);
  useProjectStore.setState(initialProjectState, true);
  useMachineStore.setState(initialMachineState, true);
  useAppStore.setState(initialAppState, true);
  vi.restoreAllMocks();
});

/** The dialog opens on "Laser a pattern"; these tests use the other modes. */
function showMode(name: 'Click points' | 'Align automatically') {
  fireEvent.click(screen.getByRole('radio', { name }));
}

describe('CameraCalibrationDialog', () => {
  it('solves and saves calibration through the camera store', async () => {
    const solveCalibration = vi.fn().mockResolvedValue(solvedCalibration);
    const saveCalibration = vi.fn().mockResolvedValue(undefined);
    const onClose = vi.fn();

    useCameraStore.setState({
      overlayState: {
        selected_camera_id: 'cam-1',
        frame: {
          handle_id: 'frame-1',
          width_px: 1920,
          height_px: 1080,
          media_type: 'image/png',
          captured_at: '2026-03-20T12:00:00Z',
          file_path: '/tmp/frame.png',
        },
        calibration: null,
        alignment: null,
        overlay_ready: true,
      },
      calibration: null,
      solveCalibration,
      saveCalibration,
      resetCalibration: vi.fn().mockResolvedValue(undefined),
    });

    render(<CameraCalibrationDialog cameraId="cam-1" onClose={onClose} />);

    fireEvent.click(screen.getByText('Solve'));

    await waitFor(() => {
      expect(solveCalibration).toHaveBeenCalledWith(
        'cam-1',
        expect.objectContaining({
          image_width_px: 1920,
          image_height_px: 1080,
          points: expect.any(Array),
        }),
      );
    });

    await screen.findByText(/Quality:/);
    fireEvent.click(screen.getByRole('button', { name: 'Save Mapping' }));

    await waitFor(() => {
      expect(saveCalibration).toHaveBeenCalledWith('cam-1', solvedCalibration);
      expect(onClose).toHaveBeenCalled();
    });
  });

  it('keeps calibration dialog open when save fails', async () => {
    const solveCalibration = vi.fn().mockResolvedValue(solvedCalibration);
    const saveCalibration = vi.fn().mockRejectedValue(new Error('save failed'));
    const onClose = vi.fn();

    useCameraStore.setState({
      overlayState: {
        selected_camera_id: 'cam-1',
        frame: {
          handle_id: 'frame-1',
          width_px: 1920,
          height_px: 1080,
          media_type: 'image/png',
          captured_at: '2026-03-20T12:00:00Z',
          file_path: '/tmp/frame.png',
        },
        calibration: null,
        alignment: null,
        overlay_ready: true,
      },
      calibration: null,
      solveCalibration,
      saveCalibration,
      resetCalibration: vi.fn().mockResolvedValue(undefined),
    });

    render(<CameraCalibrationDialog cameraId="cam-1" onClose={onClose} />);

    fireEvent.click(screen.getByText('Solve'));
    await screen.findByText(/Quality:/);

    fireEvent.click(screen.getByRole('button', { name: 'Save Mapping' }));

    await waitFor(() => {
      expect(saveCalibration).toHaveBeenCalledWith('cam-1', solvedCalibration);
    });
    expect(onClose).not.toHaveBeenCalled();
    expect(screen.getByText('Camera Mapping')).toBeDefined();
  });

  it('preserves the solved calibration when reset fails', async () => {
    const resetCalibration = vi.fn().mockResolvedValue(false);

    useCameraStore.setState({
      overlayState: {
        selected_camera_id: 'cam-1',
        frame: null,
        calibration: solvedCalibration,
        alignment: null,
        overlay_ready: true,
      },
      calibration: solvedCalibration,
      solveCalibration: vi.fn(),
      saveCalibration: vi.fn(),
      resetCalibration,
    });

    render(<CameraCalibrationDialog cameraId="cam-1" onClose={vi.fn()} />);

    expect(screen.getByText(/Quality:/)).toBeDefined();
    fireEvent.click(screen.getByRole('button', { name: 'Reset Saved' }));
    expect(resetCalibration).not.toHaveBeenCalled();
    fireEvent.click(within(screen.getByRole('dialog', { name: 'Reset Mapping' })).getByRole('button', { name: 'Reset Mapping' }));

    await waitFor(() => {
      expect(resetCalibration).toHaveBeenCalled();
    });
    expect(screen.getByText(/Quality:/)).toBeDefined();
  });

  it('invalidates a solved calibration when its points change', async () => {
    useCameraStore.setState({
      calibration: null,
      solveCalibration: vi.fn().mockResolvedValue(solvedCalibration),
      saveCalibration: vi.fn(),
      resetCalibration: vi.fn(),
    });

    render(<CameraCalibrationDialog cameraId="cam-1" onClose={vi.fn()} />);

    fireEvent.click(screen.getByText('Solve'));
    await screen.findByText(/Quality:/);
    expect((screen.getByRole('button', { name: 'Save Mapping' }) as HTMLButtonElement).disabled).toBe(false);

    fireEvent.change(screen.getAllByLabelText('Image X')[0], { target: { value: '125' } });

    expect(screen.queryByText(/Quality:/)).toBeNull();
    expect((screen.getByRole('button', { name: 'Save Mapping' }) as HTMLButtonElement).disabled).toBe(true);
  });

});

describe('CameraAlignmentDialog', () => {
  it('shows manual placement without claiming measured accuracy', () => {
    useCameraStore.setState({
      alignment: { ...solvedAlignment, source: 'manual_adjust', quality_score: 1, rmse_mm: 0 },
    });
    render(<CameraAlignmentDialog onClose={vi.fn()} />);
    showMode('Click points');
    expect(screen.getByText(/Alignment: Manual/i)).toBeTruthy();
    expect(screen.queryByText(/^Quality:|^RMSE:|^Good alignment/)).toBeNull();
    expect(screen.getByText(/^Scale:/)).toBeTruthy();
  });

  it('solves and saves alignment through the camera store', async () => {
    const solveAlignment = vi.fn().mockResolvedValue(solvedAlignment);
    const saveAlignment = vi.fn().mockResolvedValue(undefined);
    const onClose = vi.fn();

    useCameraStore.setState({
      alignment: null,
      solveAlignment,
      saveAlignment,
      resetAlignment: vi.fn().mockResolvedValue(undefined),
    });

    render(<CameraAlignmentDialog onClose={onClose} />);
    showMode('Click points');

    fireEvent.click(screen.getByText('Solve'));

    await waitFor(() => {
      expect(solveAlignment).toHaveBeenCalledWith(
        expect.objectContaining({
          points: expect.any(Array),
        }),
      );
    });

    await screen.findByText(/Quality:/);
    fireEvent.click(screen.getByRole('button', { name: 'Save Alignment' }));

    await waitFor(() => {
      expect(saveAlignment).toHaveBeenCalledWith(solvedAlignment);
      expect(onClose).toHaveBeenCalled();
    });
  });

  it('converts bottom-left workspace alignment points to canvas coordinates before solving', async () => {
    const solveAlignment = vi.fn().mockResolvedValue(solvedAlignment);
    useProjectStore.setState({
      project: makeProject({
        workspace: { bed_width_mm: 400, bed_height_mm: 300, origin: 'bottom_left' },
      }),
    });
    useCameraStore.setState({
      alignment: null,
      solveAlignment,
      saveAlignment: vi.fn().mockResolvedValue(undefined),
      resetAlignment: vi.fn().mockResolvedValue(undefined),
    });

    render(<CameraAlignmentDialog onClose={vi.fn()} />);
    showMode('Click points');

    fireEvent.click(screen.getByText('Solve'));

    await waitFor(() => {
      expect(solveAlignment).toHaveBeenCalled();
    });
    const submitted = solveAlignment.mock.calls[0][0].points;
    expect(submitted).toHaveLength(9);
    expect(submitted[0]).toEqual({
      camera_x: 10,
      camera_y: 10,
      workspace_x_mm: 40,
      workspace_y_mm: 30,
    });
    expect(submitted[8]).toEqual({
      camera_x: 90,
      camera_y: 90,
      workspace_x_mm: 360,
      workspace_y_mm: 270,
    });
  });

  it('fits the flat bed when the open drawing has different dimensions and origin', async () => {
    const profile = makeMachineProfile({ id: 'bsl', firmware_type: 'bsl', bed_width_mm: 170, bed_height_mm: 170, origin: 'bottom_left' });
    useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id });
    useProjectStore.setState({ project: makeProject({ workspace: { bed_width_mm: 400, bed_height_mm: 300, origin: 'top_left' } }) });
    const solve = vi.fn().mockResolvedValue(solvedAlignment);
    useCameraStore.setState({ alignment: null, solveAlignment: solve });
    render(<CameraAlignmentDialog onClose={vi.fn()} />);
    showMode('Click points');
    expect((screen.getAllByLabelText(/Workspace Y/)[0] as HTMLInputElement).value).toBe('153');
    fireEvent.click(screen.getByText('Solve'));
    await waitFor(() => expect(solve).toHaveBeenCalled());
    const [input, physicalBed] = solve.mock.calls[0];
    expect(physicalBed).toBe(true);
    expect(input.points[0]).toMatchObject({ workspace_x_mm: 17, workspace_y_mm: 17 });
    expect(input.points[8]).toMatchObject({ workspace_x_mm: 153, workspace_y_mm: 153 });
  });

  it('uses the actual outer ring centres for manual picks on a centred field', () => {
    const profile = makeMachineProfile({ id: 'bsl', firmware_type: 'bsl', bed_width_mm: 170, bed_height_mm: 170, origin: 'bottom_left' });
    useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id });
    const layer = { ...makeProject().layers[0], camera_pattern: { pitch_mm: 8, cols: 19, rows: 19 } };
    const objects = Array.from({ length: 361 }, (_, i) => {
      const x = 23 + 8 * (i % 19);
      const y = 23 + 8 * Math.floor(i / 19);
      return makeProjectObject({
        id: String(i), layer_id: layer.id,
        data: { type: 'shape', kind: 'ellipse', width: 3.2, height: 3.2, corner_radius: 0 },
        bounds: { min: { x: x - 1.6, y: y - 1.6 }, max: { x: x + 1.6, y: y + 1.6 } },
      });
    });
    // The inner ring is within a micron but across a rounding boundary.
    objects.push({ ...objects[180], id: 'inner', bounds: {
      min: { x: 94.20051, y: 94.2 }, max: { x: 95.80051, y: 95.8 },
    } });
    useProjectStore.setState({ project: makeProject({
      layers: [layer], objects, workspace: { bed_width_mm: 190, bed_height_mm: 190, origin: 'top_left' },
    }) });
    render(<CameraAlignmentDialog onClose={vi.fn()} />);
    showMode('Click points');
    const axis = (label: RegExp) => screen.getAllByLabelText<HTMLInputElement>(label).map((field) => Number(field.value));
    expect(axis(/^Workspace X/)).toEqual([13, 85, 157, 13, 85, 157, 13, 85, 157]);
    expect(axis(/^Workspace Y/)).toEqual([157, 157, 157, 85, 85, 85, 13, 13, 13]);
    fireEvent.click(screen.getByText('Quick setup (4 points)'));
    expect(axis(/^Workspace X/)).toEqual([13, 157, 13, 157]);
  });

  it('aligns a flat galvo laser by itself, takes the result over and shows a new picture', async () => {
    const adoptSavedAlignment = vi.fn().mockResolvedValue(undefined);
    const captureFrame = vi.fn().mockResolvedValue(undefined);
    const onClose = vi.fn();
    vi.mocked(machineService.alignBslCamera).mockResolvedValue(solvedAlignment as CameraAlignment);
    useCameraStore.setState({ adoptSavedAlignment, captureFrame });
    useMachineStore.setState({
      profiles: [makeMachineProfile({ id: 'bsl', firmware_type: 'bsl', bed_width_mm: 170, bed_height_mm: 170 })],
      activeProfileId: 'bsl',
    });
    render(<CameraAlignmentDialog onClose={onClose} />);
    showMode('Align automatically');

    fireEvent.click(screen.getByRole('button', { name: 'Align automatically' }));

    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(adoptSavedAlignment).toHaveBeenCalledWith(solvedAlignment);
    expect(captureFrame).toHaveBeenCalled();
    expect(useCameraStore.getState().focusRun).toBeNull();
  });

  it('offers Stop and stays open while a galvo laser aligns itself', async () => {
    let finish: (alignment: CameraAlignment) => void = () => {};
    vi.mocked(machineService.alignBslCamera).mockReturnValue(new Promise((resolve) => { finish = resolve; }));
    const emergencyStop = vi.fn().mockResolvedValue(undefined);
    const onClose = vi.fn();
    useCameraStore.setState({ adoptSavedAlignment: vi.fn().mockResolvedValue(undefined), captureFrame: vi.fn() });
    useMachineStore.setState({
      profiles: [makeMachineProfile({ id: 'bsl', firmware_type: 'bsl' })],
      activeProfileId: 'bsl',
      emergencyStop,
    });
    render(<CameraAlignmentDialog onClose={onClose} />);
    showMode('Align automatically');

    fireEvent.click(screen.getByRole('button', { name: 'Align automatically' }));
    expect((await screen.findByRole('status')).textContent).toBe('Aligning…');
    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    fireEvent.click(screen.getByTestId('camera-alignment-dialog-backdrop'));
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole('button', { name: 'Stop' }));
    expect(emergencyStop).toHaveBeenCalled();

    finish(solvedAlignment as CameraAlignment);
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  });

  it('says why a galvo laser could not align itself and stays open', async () => {
    const adoptSavedAlignment = vi.fn();
    const onClose = vi.fn();
    vi.mocked(machineService.alignBslCamera).mockRejectedValue('The camera did not see the framed outline.');
    useCameraStore.setState({ adoptSavedAlignment });
    useMachineStore.setState({
      profiles: [makeMachineProfile({ id: 'bsl', firmware_type: 'bsl' })],
      activeProfileId: 'bsl',
    });
    render(<CameraAlignmentDialog onClose={onClose} />);
    showMode('Align automatically');

    fireEvent.click(screen.getByRole('button', { name: 'Align automatically' }));

    expect((await screen.findByRole('alert')).textContent).toContain('did not see the framed outline');
    expect(adoptSavedAlignment).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
    expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Align automatically' }).disabled).toBe(false);
  });

  it('offers automatic alignment for a flat galvo laser only', () => {
    useMachineStore.setState({
      profiles: [makeMachineProfile({ id: 'gantry', firmware_type: 'grbl' })],
      activeProfileId: 'gantry',
    });
    render(<CameraAlignmentDialog onClose={() => {}} />);
    expect(screen.queryByRole('button', { name: 'Align automatically' })).toBeNull();
    expect(screen.queryByRole('radio', { name: 'Align automatically' })).toBeNull();
    expect(screen.getByRole('radio', { name: 'Click points' })).toBeTruthy();
    cleanup();
    useMachineStore.setState({
      profiles: [makeMachineProfile({ id: 'rotary', firmware_type: 'bsl', rotary_enabled: true })],
      activeProfileId: 'rotary',
    });
    render(<CameraAlignmentDialog onClose={() => {}} />);
    expect(screen.queryByRole('button', { name: 'Align automatically' })).toBeNull();
    expect(screen.queryByRole('radio', { name: 'Align automatically' })).toBeNull();
  });

  it('offers quick four-point and recommended wide-angle layouts', () => {
    render(<CameraAlignmentDialog onClose={vi.fn()} />);
    showMode('Click points');

    expect(screen.getAllByLabelText('Camera X')).toHaveLength(9);
    fireEvent.click(screen.getByText('Quick setup (4 points)'));
    expect(screen.getAllByLabelText('Camera X')).toHaveLength(4);
    fireEvent.click(screen.getByText('Wide-angle setup (9 points, recommended)'));
    expect(screen.getAllByLabelText('Camera X')).toHaveLength(9);
  });

  it('picks camera coordinates directly from the captured frame', () => {
    useCameraStore.setState({
      overlayState: {
        selected_camera_id: 'cam-1',
        frame: {
          handle_id: 'frame-1',
          width_px: 200,
          height_px: 100,
          media_type: 'image/png',
          captured_at: '2026-03-20T12:00:00Z',
          file_path: '/tmp/frame.png',
        },
        calibration: null,
        alignment: null,
        overlay_ready: false,
      },
      alignment: null,
      solveAlignment: vi.fn(),
      saveAlignment: vi.fn(),
      resetAlignment: vi.fn(),
    });

    render(<CameraAlignmentDialog onClose={vi.fn()} />);
    showMode('Click points');

    const preview = screen.getByRole('button', { name: 'Point 1' });
    vi.spyOn(preview, 'getBoundingClientRect').mockReturnValue({
      x: 0,
      y: 0,
      left: 0,
      top: 0,
      right: 100,
      bottom: 50,
      width: 100,
      height: 50,
      toJSON: () => ({}),
    });
    fireEvent.click(preview, { clientX: 50, clientY: 25 });

    expect((screen.getAllByLabelText('Camera X')[0] as HTMLInputElement).value).toBe('100');
    expect((screen.getAllByLabelText('Camera Y')[0] as HTMLInputElement).value).toBe('50');
    expect(screen.getByRole('button', { name: 'Point 2' })).toBeDefined();
  });

  it.each([
    ['bottom_left', true, 21, 154],
    ['top_left', true, 21, 16],
    ['bottom_left', false, 28, 146],
  ] as const)('checks a reference using %s coordinates (warp %s) without editing the fit', (origin, useWarp, x, y) => {
    const alignment: CameraAlignment = {
      ...solvedAlignment,
      image_width_px: 200, image_height_px: 100,
      transform: { scale: 0.5, rotation_deg: 0, translation_x: 3, translation_y: 4 },
      image_warp: useWarp ? {
        output_width_px: 120, output_height_px: 80, radial_coefficient: 0,
        homography: [1, 0, 0.1, 0, 1, -0.2, 0, 0, 1],
      } : null,
    };
    const saveAlignment = vi.fn();
    useProjectStore.setState({ project: makeProject({ workspace: { bed_width_mm: 170, bed_height_mm: 170, origin } }) });
    useCameraStore.setState({
      alignment, saveAlignment,
      overlayState: {
        selected_camera_id: 'cam-1', calibration: null, alignment, overlay_ready: true,
        frame: { handle_id: 'frame-1', file_path: '/tmp/frame.png', captured_at: '', media_type: 'image/png', width_px: 200, height_px: 100 },
      },
    });
    render(<CameraAlignmentDialog onClose={vi.fn()} />);
    showMode('Click points');
    const toggle = screen.getByRole('checkbox', { name: 'Check bed position' });
    fireEvent.click(toggle);
    const preview = screen.getByRole('button', { name: 'Check bed position' });
    vi.spyOn(preview, 'getBoundingClientRect').mockReturnValue(new DOMRect(10, 20, 100, 50));
    fireEvent.click(preview, { clientX: 35, clientY: 40 });
    expect(screen.getByRole('status').textContent).toBe(`Bed coordinate: X ${x}, Y ${y} mm`);
    expect((screen.getAllByLabelText('Camera X')[0] as HTMLInputElement).value).toBe('20');
    expect(saveAlignment).not.toHaveBeenCalled();
    const zoom = screen.getByRole('button', { name: 'Actual pixels (1:1)' });
    fireEvent.click(zoom);
    expect(preview.querySelector('img')?.style.width).toBe('200px');
    // The same image pixel after the full-size photo has been scrolled.
    vi.mocked(preview.getBoundingClientRect).mockReturnValue(new DOMRect(-20, -10, 200, 100));
    fireEvent.click(preview, { clientX: 30, clientY: 30 });
    expect(screen.getByRole('status').textContent).toBe(`Bed coordinate: X ${x}, Y ${y} mm`);
    fireEvent.click(zoom);
    expect(preview.querySelector('img')?.style.width).toBe('');
    fireEvent.click(toggle);
    expect(screen.queryByRole('status')).toBeNull();
    expect(screen.getByRole('button', { name: 'Point 1' })).toBeDefined();
    fireEvent.click(screen.getByRole('button', { name: 'Save Alignment' }));
    expect(saveAlignment).toHaveBeenCalledWith(alignment);
  });

  it('uses Enter to advance between fields without closing the alignment dialog', () => {
    const onClose = vi.fn();
    render(<CameraAlignmentDialog onClose={onClose} />);
    showMode('Click points');

    const inputs = screen.getAllByLabelText('Camera X');
    inputs[0].focus();
    fireEvent.keyDown(inputs[0], { key: 'Enter' });

    expect(onClose).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(screen.getAllByLabelText('Camera Y')[0]);
  });

  it('blocks a solve when point pairs contain duplicate camera coordinates', () => {
    render(<CameraAlignmentDialog onClose={vi.fn()} />);
    showMode('Click points');

    const cameraXInputs = screen.getAllByLabelText('Camera X');
    const cameraYInputs = screen.getAllByLabelText('Camera Y');
    fireEvent.change(cameraXInputs[1], { target: { value: cameraXInputs[0].getAttribute('value') ?? '10' } });
    fireEvent.change(cameraYInputs[1], { target: { value: cameraYInputs[0].getAttribute('value') ?? '10' } });

    expect(screen.getByText('Two or more camera points are at the same location.')).toBeDefined();
    expect((screen.getByText('Solve') as HTMLButtonElement).disabled).toBe(true);
  });

  it('keeps alignment dialog open when save fails', async () => {
    const solveAlignment = vi.fn().mockResolvedValue(solvedAlignment);
    const saveAlignment = vi.fn().mockRejectedValue(new Error('save failed'));
    const onClose = vi.fn();

    useCameraStore.setState({
      alignment: null,
      solveAlignment,
      saveAlignment,
      resetAlignment: vi.fn().mockResolvedValue(undefined),
    });

    render(<CameraAlignmentDialog onClose={onClose} />);
    showMode('Click points');

    fireEvent.click(screen.getByText('Solve'));
    await screen.findByText(/Quality:/);

    fireEvent.click(screen.getByRole('button', { name: 'Save Alignment' }));

    await waitFor(() => {
      expect(saveAlignment).toHaveBeenCalledWith(solvedAlignment);
    });
    expect(onClose).not.toHaveBeenCalled();
    expect(screen.getByText('Camera Alignment')).toBeDefined();
  });

  it('preserves the solved alignment when reset fails', async () => {
    const resetAlignment = vi.fn().mockResolvedValue(false);

    useCameraStore.setState({
      alignment: solvedAlignment,
      solveAlignment: vi.fn(),
      saveAlignment: vi.fn(),
      resetAlignment,
    });

    render(<CameraAlignmentDialog onClose={vi.fn()} />);
    showMode('Click points');

    expect(screen.getByText(/Quality:/)).toBeDefined();
    fireEvent.click(screen.getByRole('button', { name: 'Reset Saved' }));
    expect(resetAlignment).not.toHaveBeenCalled();
    fireEvent.click(within(screen.getByRole('dialog', { name: 'Reset Alignment' })).getByRole('button', { name: 'Reset Alignment' }));

    await waitFor(() => {
      expect(resetAlignment).toHaveBeenCalled();
    });
    expect(screen.getByText(/Quality:/)).toBeDefined();
  });

  it('invalidates a solved alignment when its points change', async () => {
    useCameraStore.setState({
      alignment: null,
      solveAlignment: vi.fn().mockResolvedValue(solvedAlignment),
      saveAlignment: vi.fn(),
      resetAlignment: vi.fn(),
    });

    render(<CameraAlignmentDialog onClose={vi.fn()} />);
    showMode('Click points');

    fireEvent.click(screen.getByText('Solve'));
    await screen.findByText(/Quality:/);
    expect((screen.getByRole('button', { name: 'Save Alignment' }) as HTMLButtonElement).disabled).toBe(false);

    fireEvent.change(screen.getAllByLabelText('Camera X')[0], { target: { value: '25' } });

    expect(screen.queryByText(/Quality:/)).toBeNull();
    expect((screen.getByRole('button', { name: 'Save Alignment' }) as HTMLButtonElement).disabled).toBe(true);
  });

});

describe('CameraAlignmentDialog: Laser a pattern', () => {
  const beforeFrame = { handle_id: 'frame-before', file_path: '/tmp/before.png', captured_at: '', media_type: 'image/png', width_px: 1280, height_px: 960 };
  const afterFrame = { ...beforeFrame, handle_id: 'frame-after', file_path: '/tmp/after.png' };
  const patternAlignment: CameraAlignment = {
    solved_at: '2026-12-11T12:00:00Z',
    transform: { scale: 0.3, rotation_deg: 0.5, translation_x: 2, translation_y: 3 },
    image_width_px: 1280,
    image_height_px: 960,
    rmse_mm: 0.254,
    quality_score: 0.97,
    source: 'pattern',
    pattern_fit: {
      lens: { kind: 'fisheye', focal_px: [600, 600], center_px: [640, 480], distortion: [0.01, 0, 0, 0] },
      pose: { rotation: [0, 0, 0], translation_mm: [0, 0, 300] },
      measured_area_mm: [12, 18, 360, 250],
      typical_error_mm: 0.254,
      worst_error_mm: 1.27,
      point_count: 63,
    },
  };
  const oldAlignment = { ...solvedAlignment, source: 'solved_points' } as CameraAlignment;

  /** A camera whose pictures come out as the before, then the after picture. */
  function setUpCamera(overrides: Partial<ReturnType<typeof useCameraStore.getState>> = {}) {
    const frames = [beforeFrame, afterFrame];
    let later = 0;
    const captureFrame = vi.fn(async () => {
      // Every capture gives a new picture handle.
      const frame = frames.shift() ?? { ...afterFrame, handle_id: `frame-later-${++later}` };
      useCameraStore.setState((state) => ({
        captureStage: 'success',
        overlayState: { ...state.overlayState!, frame },
      }));
    });
    const saveAlignment = vi.fn().mockResolvedValue(undefined);
    useCameraStore.setState({
      selectedCameraId: 'cam-1',
      alignment: oldAlignment,
      overlayState: {
        selected_camera_id: 'cam-1', calibration: null, alignment: oldAlignment, overlay_ready: true,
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
    const solvePattern = vi.spyOn(cameraService, 'solvePatternAlignment').mockResolvedValue({ alignment: patternAlignment, pixels: [[125, 120]] });
    return { captureFrame, saveAlignment, applyBackendProjectUpdate, placePattern, solvePattern, placed };
  }

  const modeNames = () => within(screen.getByRole('radiogroup', { name: 'How to line up' }))
    .getAllByRole('radio').map((radio) => radio.textContent);
  const placedText = /The pattern is on the canvas as the Camera pattern layer/;
  async function waitForLineUp() {
    // The placement notice can appear while the before photo is pending.
    await screen.findByText(placedText);
    await waitFor(() => expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Line up' }).disabled).toBe(false));
  }

  it('retries misordered picks on the same cropped photo without a zoom target', async () => {
    const { solvePattern, captureFrame } = setUpCamera();
    const cropped = { found: 35, total: 63, centre: null, can_mark: true };
    solvePattern.mockResolvedValueOnce(cropped).mockResolvedValueOnce(cropped);
    render(<CameraAlignmentDialog onClose={vi.fn()} />);
    const click = (name: string) => fireEvent.click(screen.getByRole('button', { name }));
    click('Add pattern to project');
    await waitForLineUp();
    click('Line up');
    await screen.findByRole('alert');
    click('Mark rings manually');
    const pick = (n: number, x: number, y: number) => {
      const photo = screen.getByRole('button', { name: 'Point ' + n });
      photo.getBoundingClientRect = () => ({ left: 0, top: 0, width: 320, height: 240 } as DOMRect);
      fireEvent.click(photo, { clientX: x, clientY: y, detail: 1 });
    };
    pick(1, 100, 120);
    pick(2, 100, 160);
    pick(3, 120, 120);
    click('Solve');
    await screen.findByText(/Check the order/);
    expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Solve' }).disabled).toBe(true);
    pick(1, 100, 120);
    pick(2, 120, 120);
    pick(3, 100, 160);
    click('Solve');
    await screen.findByText(/^Lined up from/);
    expect(captureFrame).toHaveBeenCalledTimes(2);
    expect(solvePattern).toHaveBeenLastCalledWith('frame-after', 'frame-before', 'cam-1',
      [[400, 480], [480, 480], [400, 640]]);
  });

  it('offers Line up after manual marks lose the grid centre', async () => {
    const { solvePattern } = setUpCamera();
    solvePattern
      .mockResolvedValueOnce({ found: 60, total: 63, centre: [640, 480] })
      .mockResolvedValueOnce({ found: 33, total: 63, centre: null });
    render(<CameraAlignmentDialog onClose={vi.fn()} />);
    const click = (name: string) => fireEvent.click(screen.getByRole('button', { name }));
    click('Add pattern to project');
    await waitForLineUp();
    click('Line up');
    await screen.findByRole('alert');
    click('Mark rings manually');
    for (let i = 1; i <= 3; i++) {
      const photo = screen.getByRole('button', { name: 'Point ' + i });
      photo.getBoundingClientRect = () => ({ left: 10, top: 10, width: 320, height: 240 } as DOMRect);
      fireEvent.click(photo, { clientX: 140 + i * 20, clientY: 130, detail: 1 });
    }
    click('Solve');
    expect((screen.getByRole('radio', { name: 'Click points' }) as HTMLButtonElement).disabled).toBe(true);
    await screen.findByText(/Check the order/);
    expect(screen.getByRole('button', { name: 'Line up again' })).toBeTruthy();
  });


  async function placeAndLineUp() {
    fireEvent.click(screen.getByRole('button', { name: 'Add pattern to project' }));
    await waitForLineUp();
    fireEvent.click(screen.getByRole('button', { name: 'Line up' }));
    await screen.findByText(/^Lined up from/);
  }

  it('opens on Laser a pattern, listed first', () => {
    setUpCamera();
    render(<CameraAlignmentDialog onClose={vi.fn()} />);
    const modes = modeNames();
    expect(modes).toEqual(['Laser a pattern', 'Click points']);
    expect(screen.getByRole('radio', { name: 'Laser a pattern' }).getAttribute('aria-checked')).toBe('true');
    expect(screen.getByText('Put a flat piece of cardboard or wood on the bed, at least this size.')).toBeTruthy();
  });

  it('places the pattern sized to the workspace and takes a before picture', async () => {
    const { placePattern, captureFrame, applyBackendProjectUpdate, placed } = setUpCamera();
    render(<CameraAlignmentDialog onClose={vi.fn()} />);

    expect((screen.getByLabelText('Width (mm)') as HTMLInputElement).value).toBe('400');
    expect((screen.getByLabelText('Height (mm)') as HTMLInputElement).value).toBe('300');
    fireEvent.change(screen.getByLabelText('Height (mm)'), { target: { value: '250' } });
    fireEvent.click(screen.getByRole('button', { name: 'Add pattern to project' }));

    expect(await screen.findByText(/mark thin, closed rings without cutting through the material/)).toBeTruthy();
    expect(placePattern).toHaveBeenCalledWith(400, 250, 'cam-1');
    expect(applyBackendProjectUpdate).toHaveBeenCalledWith(placed.project, { selectedLayerId: 'pattern-layer' });
    await waitFor(() => expect(captureFrame).toHaveBeenCalledTimes(1));
    expect(screen.getByRole('button', { name: 'Line up' })).toBeTruthy();
  });

  it('sizes the pattern to the field on a galvo and converts inches to mm', async () => {
    const { placePattern } = setUpCamera();
    useAppStore.setState({ settings: { display_unit: 'inches' } as AppSettings });
    const bsl = makeMachineProfile({ id: 'bsl', firmware_type: 'bsl', bed_width_mm: 170, bed_height_mm: 170, galvo: {} as never });
    useMachineStore.setState({ profiles: [bsl], activeProfileId: 'bsl' });
    render(<CameraAlignmentDialog onClose={vi.fn()} />);

    expect(modeNames())
      .toEqual(['Laser a pattern', 'Click points', 'Align automatically']);
    expect((screen.getByLabelText('Width (in)') as HTMLInputElement).value).toBe('6.6929');
    fireEvent.change(screen.getByLabelText('Width (in)'), { target: { value: '5' } });
    fireEvent.click(screen.getByRole('button', { name: 'Add pattern to project' }));
    await waitForLineUp();
    expect(placePattern.mock.calls[0][0]).toBeCloseTo(127);
    expect(placePattern.mock.calls[0][1]).toBeCloseTo(170);
  });

  it('lines up after the burn and shows rings, typical and worst error in the user units', async () => {
    const { solvePattern } = setUpCamera();
    useAppStore.setState({ settings: { display_unit: 'inches' } as AppSettings });
    render(<CameraAlignmentDialog onClose={vi.fn()} />);

    await placeAndLineUp();

    expect(solvePattern).toHaveBeenCalledWith('frame-after', 'frame-before', 'cam-1');
    expect(screen.getByText('Lined up from 63 rings. Typical error 0.0100 in, worst 0.0500 in.')).toBeTruthy();
    expect(screen.getByText('Outside the outlined area the picture is estimated.')).toBeTruthy();
    expect(screen.getByText('Fisheye lens measured from the pattern (experimental)')).toBeTruthy();
    expect(screen.queryByText(/Factory lens/)).toBeNull();
    expect(useCameraStore.getState().measuredArea).toEqual([12, 18, 360, 250]);
    expect(useCameraStore.getState().measuredAreaField).toBeNull();
  });

  it('guides recovery on the same photo and previews measured points before saving', async () => {
    const { solvePattern, saveAlignment, captureFrame } = setUpCamera();
    const bsl = makeMachineProfile({ id: 'bsl', firmware_type: 'bsl' });
    useMachineStore.setState({ profiles: [bsl], activeProfileId: 'bsl' });
    const missing = { found: 60, total: 63, centre: [640, 480] as [number, number] };
    solvePattern.mockResolvedValueOnce(missing).mockResolvedValueOnce(missing);
    const first = render(<CameraAlignmentDialog onClose={vi.fn()} />);
    const click = (name: string) => fireEvent.click(screen.getByRole('button', { name }));
    expect(screen.getByText(/Prepare$/).getAttribute('aria-current')).toBe('step');
    const focusReminder = screen.getByText(/Focus the laser on the surface of the material before placing the pattern/);
    expect(focusReminder.closest('details')?.open).toBe(true);
    click('Add pattern to project');
    await waitForLineUp();
    expect(screen.getByText(/Burn$/).getAttribute('aria-current')).toBe('step');
    first.unmount();
    render(<CameraAlignmentDialog onClose={vi.fn()} />);
    expect(screen.getByText(/Capture$/).getAttribute('aria-current')).toBe('step');
    expect(screen.getByText(/clear the positioning dots/)).toBeTruthy();
    click('Line up');
    expect((await screen.findByRole('alert')).textContent).toContain('60 of 63');
    expect(screen.queryByRole('button', { name: 'Save' })).toBeNull();
    click('Mark rings manually');
    const pick = (i: number, x: number, y: number) => {
      const photo = screen.getByRole('button', { name: 'Point ' + i });
      photo.getBoundingClientRect = () => ({ left: 10, top: 10, width: 320, height: 240 } as DOMRect);
      fireEvent.click(photo, { clientX: x + 10, clientY: y + 10 });
    };
    pick(1, 160, 120);
    click('Undo');
    expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Solve' }).disabled).toBe(true);
    for (const offset of [0, 40]) {
      pick(1, 160, 120);
      pick(2, 160 + offset, 120);
      pick(3, 160, 200);
      click('Solve');
      if (!offset) expect((await screen.findByRole('alert')).textContent).toContain('Check the order');
    }
    await screen.findByText(/^Lined up from/);
    expect(screen.getByText(/Verify$/).getAttribute('aria-current')).toBe('step');
    expect(document.querySelector('image')?.getAttribute('href')).toBe('asset:///tmp/after.png');
    expect(captureFrame).toHaveBeenCalledTimes(2);
    expect(solvePattern).toHaveBeenLastCalledWith('frame-after', 'frame-before', 'cam-1',
      [[640, 480], [680, 480], [640, 560]]);
    expect(saveAlignment).not.toHaveBeenCalled();
    click('Save');
    await waitFor(() => expect(saveAlignment).toHaveBeenCalledWith(patternAlignment));
  });

  it('can cancel picking marks and take a fresh photo without a new burn', async () => {
    const { solvePattern, placePattern, saveAlignment, captureFrame } = setUpCamera();
    solvePattern.mockResolvedValueOnce({ found: 61, total: 63, centre: [640, 480] });
    render(<CameraAlignmentDialog onClose={vi.fn()} />);
    const click = (name: string) => fireEvent.click(screen.getByRole('button', { name }));
    click('Add pattern to project');
    await waitForLineUp();
    click('Line up');
    await screen.findByRole('alert');
    expect(screen.queryByText(/positioning dots/)).toBeNull();
    click('Mark rings manually');
    click('Cancel');
    click('Line up again');
    await screen.findByText(/^Lined up from/);
    expect(captureFrame).toHaveBeenCalledTimes(3);
    expect(placePattern).toHaveBeenCalledTimes(1);
    expect(saveAlignment).not.toHaveBeenCalled();
  });

  it('previews a fixed factory lens only while reviewing the new pattern fit', async () => {
    const { solvePattern, saveAlignment } = setUpCamera();
    const alignment: CameraAlignment = {
      ...patternAlignment,
      pattern_fit: { ...patternAlignment.pattern_fit!, factory_lens: true,
        lens: { kind: 'pinhole', focal_px: [600, 600], center_px: [640, 480], distortion: [0, 0, 0, 0, 0] } },
    };
    solvePattern.mockResolvedValue({ alignment, pixels: [[125, 120]] });
    const result = render(<CameraAlignmentDialog onClose={vi.fn()} />);
    await placeAndLineUp();
    expect(screen.getByText('Factory lens correction applied')).toBeTruthy();
    // The verification text renders before the effect publishes the frame to the canvas.
    await waitFor(() => expect(useCameraStore.getState().alignmentPreview).toEqual({ frameId: 'frame-after', alignment }));
    expect(useCameraStore.getState().alignment).toBe(oldAlignment);
    result.unmount();
    expect(useCameraStore.getState().alignmentPreview).toBeNull();
    expect(saveAlignment).not.toHaveBeenCalled();
  });

  it('saves the typed board thickness without requiring a blur before Save', async () => {
    const { saveAlignment } = setUpCamera();
    useAppStore.setState({ settings: { display_unit: 'inches' } as AppSettings });
    const onClose = vi.fn();
    render(<CameraAlignmentDialog onClose={onClose} />);
    await placeAndLineUp();
    const input = screen.getByLabelText('Calibration board thickness (in)');
    input.focus();
    fireEvent.change(input, { target: { value: '0.5' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(saveAlignment).toHaveBeenCalledWith({
      ...patternAlignment, pattern_fit: { ...patternAlignment.pattern_fit, calibration_thickness_mm: 12.7 },
    });
  });

  it('keeps verification on the board and saves its thickness in mm across unit changes', async () => {
    const { saveAlignment } = setUpCamera();
    useAppStore.setState({ settings: { display_unit: 'inches' } as AppSettings });
    render(<CameraAlignmentDialog onClose={vi.fn()} />);
    await placeAndLineUp();
    const input = screen.getByLabelText('Calibration board thickness (in)');
    fireEvent.change(input, { target: { value: '0.5' } });
    fireEvent.blur(input);
    act(() => useAppStore.setState({ settings: { display_unit: 'mm' } as AppSettings }));
    expect(screen.getByLabelText<HTMLInputElement>('Calibration board thickness (mm)').value).toBe('12.7');
    expect(useCameraStore.getState().alignmentPreview?.alignment).toEqual(patternAlignment);
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(saveAlignment).toHaveBeenCalledWith({
      ...patternAlignment, pattern_fit: { ...patternAlignment.pattern_fit, calibration_thickness_mm: 12.7 },
    }));
  });

  it('ignores the board field when the camera keeps its distance during focus', async () => {
    const { saveAlignment } = setUpCamera();
    render(<CameraAlignmentDialog onClose={vi.fn()} />);
    await placeAndLineUp();
    const input = screen.getByLabelText('Calibration board thickness (mm)');
    fireEvent.change(input, { target: { value: '6.35' } });
    fireEvent.blur(input);
    fireEvent.click(screen.getByLabelText(/Camera stays the same distance/));
    expect(screen.queryByLabelText(/Calibration board thickness/)).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(saveAlignment).toHaveBeenCalledWith({
      ...patternAlignment, pattern_fit: { ...patternAlignment.pattern_fit, constant_working_distance: true },
    }));
  });

  it('shows errors in mm with two decimals', async () => {
    setUpCamera();
    render(<CameraAlignmentDialog onClose={vi.fn()} />);
    await placeAndLineUp();
    expect(screen.getByText('Lined up from 63 rings. Typical error 0.25 mm, worst 1.27 mm.')).toBeTruthy();
  });

  it('keeps a centred field with the measured area', async () => {
    const { solvePattern } = setUpCamera();
    solvePattern.mockResolvedValue({ alignment: { ...patternAlignment, centered_bed_mm: [170, 170] }, pixels: [] });
    render(<CameraAlignmentDialog onClose={vi.fn()} />);
    await placeAndLineUp();
    expect(useCameraStore.getState().measuredArea).toEqual([12, 18, 360, 250]);
    expect(useCameraStore.getState().measuredAreaField).toEqual([170, 170]);
    expect(screen.queryByLabelText(/Calibration board thickness/)).toBeNull();
    fireEvent.click(screen.getByLabelText(/Camera stays the same distance/));
    expect(screen.getByLabelText('Calibration board thickness (mm)')).toBeTruthy();
  });

  it('saves the pattern alignment with the existing save call', async () => {
    const { saveAlignment } = setUpCamera();
    const onClose = vi.fn();
    render(<CameraAlignmentDialog onClose={onClose} />);
    await placeAndLineUp();

    fireEvent.click(screen.getByRole('button', { name: 'Save' }));

    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(saveAlignment).toHaveBeenCalledWith(patternAlignment);
  });

  it('keeps the measured area on the canvas after Save, once the dialog is gone', async () => {
    setUpCamera();
    const onClose = vi.fn();
    const { unmount } = render(<CameraAlignmentDialog onClose={onClose} />);
    await placeAndLineUp();
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    unmount();
    expect(useCameraStore.getState().measuredArea).toEqual([12, 18, 360, 250]);
    expect(useCameraStore.getState().measuredAreaLingers).toBe(true);
    useCameraStore.getState().endLingeringMeasuredArea();
  });

  it('takes the Camera pattern layer off the canvas on Save', async () => {
    setUpCamera();
    const layer = { ...makeProject().layers[0], id: 'pattern-layer', name: 'Camera pattern', camera_pattern: { pitch_mm: 16, cols: 13, rows: 9 } };
    const design = { ...makeProject().layers[0], id: 'design-layer', name: 'Design' };
    const removeLayer = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project: makeProject({ layers: [design, layer], objects: [] }), removeLayer });
    const onClose = vi.fn();
    render(<CameraAlignmentDialog onClose={onClose} />);
    fireEvent.click(screen.getByRole('button', { name: 'Line up' }));
    await screen.findByText(/^Lined up from/);
    expect(removeLayer).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole('button', { name: 'Save' }));

    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(removeLayer).toHaveBeenCalledTimes(1);
    expect(removeLayer).toHaveBeenCalledWith('pattern-layer');
  });

  it('saves a pattern alignment once when Save is clicked twice', async () => {
    const { saveAlignment } = setUpCamera();
    const layer = { ...makeProject().layers[0], id: 'pattern-layer', name: 'Camera pattern', camera_pattern: { pitch_mm: 16, cols: 13, rows: 9 } };
    const removeLayer = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project: makeProject({ layers: [layer], objects: [] }), removeLayer });
    const onClose = vi.fn();
    render(<CameraAlignmentDialog onClose={onClose} />);
    fireEvent.click(screen.getByRole('button', { name: 'Line up' }));
    await screen.findByText(/^Lined up from/);

    const save = screen.getByRole('button', { name: 'Save' });
    fireEvent.click(save);
    fireEvent.click(save);

    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(saveAlignment).toHaveBeenCalledTimes(1);
    expect(removeLayer).toHaveBeenCalledTimes(1);
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it('keeps the Camera pattern layer when Save fails', async () => {
    const { saveAlignment } = setUpCamera();
    saveAlignment.mockRejectedValue(new Error('disk full'));
    const layer = { ...makeProject().layers[0], id: 'pattern-layer', name: 'Camera pattern', camera_pattern: { pitch_mm: 16, cols: 13, rows: 9 } };
    const removeLayer = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ project: makeProject({ layers: [layer], objects: [] }), removeLayer });
    const onClose = vi.fn();
    render(<CameraAlignmentDialog onClose={onClose} />);
    fireEvent.click(screen.getByRole('button', { name: 'Line up' }));
    await screen.findByText(/^Lined up from/);
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(saveAlignment).toHaveBeenCalled());
    expect(removeLayer).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
  });

  it('says it is lining up while the line-up runs', async () => {
    const { solvePattern } = setUpCamera();
    let finish!: (alignment: CameraAlignment) => void;
    solvePattern.mockReturnValue(new Promise((resolve) => { finish = (alignment) => resolve({ alignment, pixels: [] }); }));
    render(<CameraAlignmentDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByRole('button', { name: 'Add pattern to project' }));
    await waitForLineUp();
    expect(screen.queryByText('Lining up…')).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'Line up' }));

    expect((await screen.findByRole('status')).textContent).toBe('Lining up…');
    finish(patternAlignment);
    await screen.findByText(/^Lined up from/);
    expect(screen.queryByText('Lining up…')).toBeNull();
  });

  it('places the pattern and shows a notice to fix before the burn', async () => {
    const { placePattern, placed } = setUpCamera();
    const notice = 'Before burning the pattern, set Start From to Absolute Coords and turn off rotary.';
    placePattern.mockResolvedValue({ ...placed, notice });
    render(<CameraAlignmentDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByRole('button', { name: 'Add pattern to project' }));
    await waitForLineUp();
    expect(screen.getByText(notice)).toBeTruthy();
    expect(screen.queryByRole('alert')).toBeNull();
    expect(screen.getByRole('button', { name: 'Line up' })).toBeTruthy();
  });

  it('shows the service message when too few rings are found and keeps the old alignment', async () => {
    const { solvePattern, saveAlignment } = setUpCamera();
    const message = 'Only 12 rings were found, so line up again in brighter light.';
    solvePattern.mockRejectedValue(new Error(message));
    render(<CameraAlignmentDialog onClose={vi.fn()} />);

    fireEvent.click(screen.getByRole('button', { name: 'Add pattern to project' }));
    await waitForLineUp();
    fireEvent.click(screen.getByRole('button', { name: 'Line up' }));

    expect((await screen.findByRole('alert')).textContent).toBe(message);
    expect(screen.queryByText(/^Lined up from/)).toBeNull();
    expect(screen.queryByRole('button', { name: 'Save' })).toBeNull();
    expect(saveAlignment).not.toHaveBeenCalled();
    expect(useCameraStore.getState().alignment).toBe(oldAlignment);
    expect(useCameraStore.getState().measuredArea).toBeNull();
  });

  it('shows the service message when the pattern cannot be placed', async () => {
    const { placePattern, captureFrame } = setUpCamera();
    placePattern.mockRejectedValue('Enter a pattern width and height that fit on the work area.');
    render(<CameraAlignmentDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByRole('button', { name: 'Add pattern to project' }));
    expect((await screen.findByRole('alert')).textContent)
      .toBe('Enter a pattern width and height that fit on the work area.');
    expect(captureFrame).not.toHaveBeenCalled();
    expect(screen.queryByRole('button', { name: 'Line up' })).toBeNull();
  });

  it('clears the outlined area on Line up again, on a mode switch and on close', async () => {
    setUpCamera();
    const onClose = vi.fn();
    render(<CameraAlignmentDialog onClose={onClose} />);
    await placeAndLineUp();
    expect(useCameraStore.getState().measuredArea).not.toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'Line up again' }));
    expect(useCameraStore.getState().measuredArea).toBeNull();
    expect(useCameraStore.getState().alignmentPreview).toBeNull();
    expect(screen.queryByText(/^Lined up from/)).toBeNull();
    await screen.findByText(/^Lined up from/);
    expect(useCameraStore.getState().measuredArea).not.toBeNull();

    showMode('Click points');
    expect(useCameraStore.getState().measuredArea).toBeNull();
    fireEvent.click(screen.getByRole('radio', { name: 'Laser a pattern' }));
    expect(screen.queryByText(/^Lined up from/)).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'Line up' }));
    await screen.findByText(/^Lined up from/);
    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    expect(onClose).toHaveBeenCalled();
    expect(useCameraStore.getState().measuredArea).toBeNull();
  });

  it('guides a GRBL user from focus to capture and remembers the before picture across the burn', async () => {
    const { solvePattern, placePattern } = setUpCamera();
    const gantry = makeMachineProfile({ id: 'gantry', firmware_type: 'grbl' });
    useMachineStore.setState({ profiles: [gantry], activeProfileId: gantry.id });
    const first = render(<CameraAlignmentDialog onClose={vi.fn()} />);
    expect(screen.getByText(/Focus the laser on the surface/).closest('details')?.open).toBe(true);
    fireEvent.change(screen.getByLabelText('Width (mm)'), { target: { value: '200' } });
    fireEvent.click(screen.getByRole('button', { name: 'Add pattern to project' }));
    await waitForLineUp();
    first.unmount();

    // The user burns the pattern from Laser Control, then opens the dialog again.
    render(<CameraAlignmentDialog onClose={vi.fn()} />);
    expect(screen.getByText(/Capture$/).getAttribute('aria-current')).toBe('step');
    expect(screen.queryByText(/clear the positioning dots/)).toBeNull();
    expect(screen.queryByText(placedText)).toBeNull();
    expect((screen.getByLabelText('Width (mm)') as HTMLInputElement).value).toBe('200');
    fireEvent.click(screen.getByRole('button', { name: 'Line up' }));
    await screen.findByText(/^Lined up from/);
    expect(solvePattern).toHaveBeenCalledWith('frame-after', 'frame-before', 'cam-1');
    expect(placePattern).toHaveBeenCalledTimes(1);
  });

  it('starts over after a pattern alignment is saved', async () => {
    setUpCamera();
    const first = render(<CameraAlignmentDialog onClose={vi.fn()} />);
    await placeAndLineUp();
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(useCameraStore.getState().saveAlignment).toHaveBeenCalled());
    first.unmount();
    render(<CameraAlignmentDialog onClose={vi.fn()} />);
    expect(screen.queryByText(placedText)).toBeNull();
    expect(screen.queryByRole('button', { name: 'Line up' })).toBeNull();
  });

  it('Line up again takes a new picture and lines up once more', async () => {
    const { captureFrame, solvePattern } = setUpCamera();
    render(<CameraAlignmentDialog onClose={vi.fn()} />);
    await placeAndLineUp();
    expect(captureFrame).toHaveBeenCalledTimes(2);
    expect(solvePattern).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByRole('button', { name: 'Line up again' }));

    await waitFor(() => expect(solvePattern).toHaveBeenCalledTimes(2));
    expect(captureFrame).toHaveBeenCalledTimes(3);
    expect(solvePattern).toHaveBeenLastCalledWith('frame-later-1', 'frame-before', 'cam-1');
    expect(await screen.findByText(/^Lined up from/)).toBeTruthy();
  });

  it('offers Line up for a pattern already on the canvas, after a restart, without a before picture', async () => {
    const { solvePattern, placePattern } = setUpCamera();
    const layer = { ...makeProject().layers[0], id: 'pattern-layer', name: 'Camera pattern', camera_pattern: { pitch_mm: 16, cols: 13, rows: 9 } };
    useProjectStore.setState({ project: makeProject({ layers: [layer], objects: [] }) });
    render(<CameraAlignmentDialog onClose={vi.fn()} />);

    const lineUp = screen.getByRole('button', { name: 'Line up' });
    expect(lineUp.className).toContain('bg-bb-accent');
    expect(screen.getByRole('button', { name: 'Add pattern to project' }).className).not.toContain('bg-bb-accent');
    fireEvent.click(lineUp);

    await screen.findByText(/^Lined up from/);
    expect(solvePattern).toHaveBeenCalledWith('frame-before', null, 'cam-1');
    expect(placePattern).not.toHaveBeenCalled();
  });

  it('emphasizes closing for the burn before taking a new photo', async () => {
    setUpCamera();
    render(<CameraAlignmentDialog onClose={vi.fn()} />);
    expect(screen.getByRole('button', { name: 'Add pattern to project' }).className).toContain('bg-bb-accent');
    fireEvent.click(screen.getByRole('button', { name: 'Add pattern to project' }));
    await waitForLineUp();
    expect(screen.getAllByRole('button', { name: 'Close' }).some((button) => button.className.includes('bg-bb-accent'))).toBe(true);
    expect(screen.getByRole('button', { name: 'Line up' }).className).not.toContain('bg-bb-accent');
    expect(screen.getByRole('button', { name: 'Add pattern to project' }).className).not.toContain('bg-bb-accent');
  });

  it('clears the outlined area when the dialog goes away', async () => {
    setUpCamera();
    const { unmount } = render(<CameraAlignmentDialog onClose={vi.fn()} />);
    await placeAndLineUp();
    unmount();
    expect(useCameraStore.getState().measuredArea).toBeNull();
  });

  it('describes a saved pattern lens instead of calling it the factory lens', () => {
    const saved: CameraAlignment = {
      ...patternAlignment,
      pattern_fit: { ...patternAlignment.pattern_fit!, lens: { kind: 'pinhole', focal_px: [600, 600], center_px: [640, 480], distortion: [0, 0, 0, 0, 0] } },
      image_warp: {
        output_width_px: 1280, output_height_px: 960, homography: [1, 0, 0, 0, 1, 0, 0, 0, 1], radial_coefficient: 0,
        pinhole_lens: { focal_px: [600, 600], center_px: [640, 480], distortion: [0, 0, 0, 0, 0] },
      },
    };
    useCameraStore.setState({ alignment: saved });
    render(<CameraAlignmentDialog onClose={vi.fn()} />);
    showMode('Click points');
    expect(screen.getByText('Standard lens measured from the pattern')).toBeTruthy();
    expect(screen.queryByText('Factory lens correction applied')).toBeNull();
  });
});
