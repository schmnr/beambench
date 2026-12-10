import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { CameraCalibrationDialog } from '../CameraCalibrationDialog';
import {
  CameraAlignmentDialog,
  resetCameraAlignmentDraftsForTests,
} from '../CameraAlignmentDialog';
import { useCameraStore } from '../../../stores/cameraStore';
import { useProjectStore } from '../../../stores/projectStore';
import { useMachineStore } from '../../../stores/machineStore';
import { makeMachineProfile, makeProject } from '../../../test-utils/projectFixtures';
import type { CameraAlignment } from '../../../types/camera';
import { machineService } from '../../../services/machineService';

vi.mock('../../../services/machineService', () => ({
  machineService: { alignG3Camera: vi.fn() },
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
});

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
    fireEvent.click(screen.getByText('Save Mapping'));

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

    fireEvent.click(screen.getByText('Save Mapping'));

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
    fireEvent.click(screen.getByText('Reset Saved'));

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
    expect((screen.getByText('Save Mapping') as HTMLButtonElement).disabled).toBe(false);

    fireEvent.change(screen.getAllByLabelText('Image X')[0], { target: { value: '125' } });

    expect(screen.queryByText(/Quality:/)).toBeNull();
    expect((screen.getByText('Save Mapping') as HTMLButtonElement).disabled).toBe(true);
  });

});

describe('CameraAlignmentDialog', () => {
  it('shows manual placement without claiming measured accuracy', () => {
    useCameraStore.setState({
      alignment: { ...solvedAlignment, source: 'manual_adjust', quality_score: 1, rmse_mm: 0 },
    });
    render(<CameraAlignmentDialog onClose={vi.fn()} />);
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

    fireEvent.click(screen.getByText('Solve'));

    await waitFor(() => {
      expect(solveAlignment).toHaveBeenCalledWith(
        expect.objectContaining({
          points: expect.any(Array),
        }),
      );
    });

    await screen.findByText(/Quality:/);
    fireEvent.click(screen.getByText('Save Alignment'));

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

  it('fits the flat G3 bed when the open drawing has different dimensions and origin', async () => {
    const profile = makeMachineProfile({ id: 'g3', firmware_type: 'bsl', bed_width_mm: 170, bed_height_mm: 170, origin: 'bottom_left' });
    useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id });
    useProjectStore.setState({ project: makeProject({ workspace: { bed_width_mm: 400, bed_height_mm: 300, origin: 'top_left' } }) });
    const solve = vi.fn().mockResolvedValue(solvedAlignment);
    useCameraStore.setState({ alignment: null, solveAlignment: solve });
    render(<CameraAlignmentDialog onClose={vi.fn()} />);
    expect((screen.getAllByLabelText(/Workspace Y/)[0] as HTMLInputElement).value).toBe('153');
    fireEvent.click(screen.getByText('Solve'));
    await waitFor(() => expect(solve).toHaveBeenCalled());
    const [input, physicalBed] = solve.mock.calls[0];
    expect(physicalBed).toBe(true);
    expect(input.points[0]).toMatchObject({ workspace_x_mm: 17, workspace_y_mm: 17 });
    expect(input.points[8]).toMatchObject({ workspace_x_mm: 153, workspace_y_mm: 153 });
  });

  it('aligns a flat G3 by itself, takes the result over and shows a new picture', async () => {
    const adoptSavedAlignment = vi.fn().mockResolvedValue(undefined);
    const captureFrame = vi.fn().mockResolvedValue(undefined);
    const onClose = vi.fn();
    vi.mocked(machineService.alignG3Camera).mockResolvedValue(solvedAlignment as CameraAlignment);
    useCameraStore.setState({ adoptSavedAlignment, captureFrame });
    useMachineStore.setState({
      profiles: [makeMachineProfile({ id: 'g3', firmware_type: 'bsl', bed_width_mm: 170, bed_height_mm: 170 })],
      activeProfileId: 'g3',
    });
    render(<CameraAlignmentDialog onClose={onClose} />);

    fireEvent.click(screen.getByRole('button', { name: 'Align automatically' }));

    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(adoptSavedAlignment).toHaveBeenCalledWith(solvedAlignment);
    expect(captureFrame).toHaveBeenCalled();
    expect(useCameraStore.getState().autofocusing).toBe(false);
  });

  it('offers Stop and stays open while a G3 aligns itself', async () => {
    let finish: (alignment: CameraAlignment) => void = () => {};
    vi.mocked(machineService.alignG3Camera).mockReturnValue(new Promise((resolve) => { finish = resolve; }));
    const emergencyStop = vi.fn().mockResolvedValue(undefined);
    const onClose = vi.fn();
    useCameraStore.setState({ adoptSavedAlignment: vi.fn().mockResolvedValue(undefined), captureFrame: vi.fn() });
    useMachineStore.setState({
      profiles: [makeMachineProfile({ id: 'g3', firmware_type: 'bsl' })],
      activeProfileId: 'g3',
      emergencyStop,
    });
    render(<CameraAlignmentDialog onClose={onClose} />);

    fireEvent.click(screen.getByRole('button', { name: 'Align automatically' }));
    expect((await screen.findByRole('status')).textContent).toBe('Aligning…');
    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    fireEvent.click(screen.getByRole('dialog'));
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole('button', { name: 'Stop' }));
    expect(emergencyStop).toHaveBeenCalled();

    finish(solvedAlignment as CameraAlignment);
    await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
  });

  it('says why a G3 could not align itself and stays open', async () => {
    const adoptSavedAlignment = vi.fn();
    const onClose = vi.fn();
    vi.mocked(machineService.alignG3Camera).mockRejectedValue('The camera did not see the framed outline.');
    useCameraStore.setState({ adoptSavedAlignment });
    useMachineStore.setState({
      profiles: [makeMachineProfile({ id: 'g3', firmware_type: 'bsl' })],
      activeProfileId: 'g3',
    });
    render(<CameraAlignmentDialog onClose={onClose} />);

    fireEvent.click(screen.getByRole('button', { name: 'Align automatically' }));

    expect((await screen.findByRole('alert')).textContent).toContain('did not see the framed outline');
    expect(adoptSavedAlignment).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
    expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Align automatically' }).disabled).toBe(false);
  });

  it('offers automatic alignment for a flat G3 only', () => {
    useMachineStore.setState({
      profiles: [makeMachineProfile({ id: 'gantry', firmware_type: 'grbl' })],
      activeProfileId: 'gantry',
    });
    render(<CameraAlignmentDialog onClose={() => {}} />);
    expect(screen.queryByRole('button', { name: 'Align automatically' })).toBeNull();
    cleanup();
    useMachineStore.setState({
      profiles: [makeMachineProfile({ id: 'rotary', firmware_type: 'bsl', rotary_enabled: true })],
      activeProfileId: 'rotary',
    });
    render(<CameraAlignmentDialog onClose={() => {}} />);
    expect(screen.queryByRole('button', { name: 'Align automatically' })).toBeNull();
  });

  it('offers quick four-point and recommended wide-angle layouts', () => {
    render(<CameraAlignmentDialog onClose={vi.fn()} />);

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
    fireEvent.click(screen.getByText('Save Alignment'));
    expect(saveAlignment).toHaveBeenCalledWith(alignment);
  });

  it('uses Enter to advance between fields without closing the alignment dialog', () => {
    const onClose = vi.fn();
    render(<CameraAlignmentDialog onClose={onClose} />);

    const inputs = screen.getAllByLabelText('Camera X');
    inputs[0].focus();
    fireEvent.keyDown(inputs[0], { key: 'Enter' });

    expect(onClose).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(screen.getAllByLabelText('Camera Y')[0]);
  });

  it('blocks a solve when point pairs contain duplicate camera coordinates', () => {
    render(<CameraAlignmentDialog onClose={vi.fn()} />);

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

    fireEvent.click(screen.getByText('Solve'));
    await screen.findByText(/Quality:/);

    fireEvent.click(screen.getByText('Save Alignment'));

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

    expect(screen.getByText(/Quality:/)).toBeDefined();
    fireEvent.click(screen.getByText('Reset Saved'));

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

    fireEvent.click(screen.getByText('Solve'));
    await screen.findByText(/Quality:/);
    expect((screen.getByText('Save Alignment') as HTMLButtonElement).disabled).toBe(false);

    fireEvent.change(screen.getAllByLabelText('Camera X')[0], { target: { value: '25' } });

    expect(screen.queryByText(/Quality:/)).toBeNull();
    expect((screen.getByText('Save Alignment') as HTMLButtonElement).disabled).toBe(true);
  });

});
