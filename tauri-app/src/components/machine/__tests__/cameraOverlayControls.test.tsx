import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import {
  CameraCaptureActions,
  CameraOverlayControls,
  CameraOverlaySetupControls,
  CameraOverlayStatus,
  CameraStillPreview,
} from '../CameraOverlayControls';
import { useCameraStore } from '../../../stores/cameraStore';
import { useMachineStore } from '../../../stores/machineStore';
import { useProjectStore } from '../../../stores/projectStore';
import { makeMachineProfile, makeProject } from '../../../test-utils/projectFixtures';

vi.mock('../../../services/cameraFrameAsset', () => ({
  cameraFrameAssetUrl: (path: string) => `asset://${path}`,
}));

const initialCameraState = useCameraStore.getState();
const initialProjectState = useProjectStore.getState();

const frame = {
  handle_id: 'frame-1',
  file_path: '/tmp/beam-bench-camera/frame-1.png',
  width_px: 100,
  height_px: 50,
  media_type: 'image/png',
  captured_at: '2026-05-22T12:00:00Z',
};

const manualAlignment = {
  transform: {
    scale: 1,
    rotation_deg: 0,
    translation_x: 0,
    translation_y: 0,
  },
  rmse_mm: 0,
  quality_score: 1,
  solved_at: '2026-05-22T12:00:00Z',
  source: 'manual_adjust' as const,
};

const savedMapping = {
  camera_id: 'cam-1',
  image_width_px: 100,
  image_height_px: 50,
  transform: manualAlignment.transform,
  rmse_px: 0.2,
  quality_score: 0.98,
  solved_at: '2026-05-22T12:00:00Z',
};

afterEach(() => {
  cleanup();
  act(() => {
    useCameraStore.setState(initialCameraState, true);
    useProjectStore.setState(initialProjectState, true);
  });
});

describe('CameraOverlayControls', () => {
  it("shows flat autofocus guidance only with the laser's own camera and BSL profile selected", () => {
    const initial = useMachineStore.getState();
    const profile = makeMachineProfile({ firmware_type: 'bsl' });
    try {
      useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id });
      useCameraStore.setState({ selectedCameraId: 'bsl', devices: [{
        camera_id: 'bsl', display_name: 'LP-OCM-G160U2C-J', backend_kind: 'native',
        available: true, width_px: 3264, height_px: 2448, status_text: 'Ready',
      }] });
      render(<CameraCaptureActions controlsEnabled onRescan={vi.fn()} onCapture={vi.fn()} />);
      const hint = /camera measures the blue spot/i;
      expect(screen.getByText(hint)).toBeDefined();
      act(() => useMachineStore.setState({ profiles: [{ ...profile, rotary_enabled: true }] }));
      expect(screen.queryByText(hint)).toBeNull();
      act(() => useMachineStore.setState({ profiles: [profile] }));
      expect(screen.getByText(hint)).toBeDefined();
      act(() => useCameraStore.setState({ selectedCameraId: null }));
      expect(screen.queryByText(hint)).toBeNull();
      act(() => {
        useMachineStore.setState({ activeProfileId: null });
        useCameraStore.setState({ selectedCameraId: 'bsl' });
      });
      expect(screen.queryByText(hint)).toBeNull();
    } finally {
      act(() => useMachineStore.setState(initial, true));
    }
  });

  it('uses explicit rescan and capture actions and reports capture progress', () => {
    const onRescan = vi.fn();
    const onCapture = vi.fn();
    act(() => {
      useCameraStore.setState({
        loading: false,
        captureStage: 'idle',
        error: null,
      });
    });

    const { rerender } = render(
      <CameraCaptureActions controlsEnabled onRescan={onRescan} onCapture={onCapture} />,
    );
    fireEvent.click(screen.getByText('Rescan Cameras'));
    fireEvent.click(screen.getByText('Capture New Image'));
    expect(onRescan).toHaveBeenCalledTimes(1);
    expect(onCapture).toHaveBeenCalledTimes(1);

    act(() => {
      useCameraStore.setState({ loading: true, captureStage: 'retrying' });
    });
    rerender(<CameraCaptureActions controlsEnabled onRescan={onRescan} onCapture={onCapture} />);
    expect(screen.getAllByText('Retrying camera…').length).toBeGreaterThan(0);
  });

  it('explains that a failed replacement capture preserved the last good frame', () => {
    act(() => {
      useCameraStore.setState({
        overlayState: {
          selected_camera_id: 'cam-1',
          frame,
          calibration: null,
          alignment: null,
          overlay_ready: false,
        },
        loading: false,
        captureStage: 'error',
        error: 'Timed out waiting for camera frame',
      });
    });

    render(<CameraCaptureActions controlsEnabled onRescan={vi.fn()} onCapture={vi.fn()} />);

    expect(screen.getByText('Capture failed. Your last good image and alignment are still active.')).toBeDefined();
  });

  it('renders no-frame, preview, adjusting, unsaved, and saved status states', () => {
    render(<CameraOverlayStatus />);
    expect(screen.getByText('Overlay: No frame')).toBeDefined();
    cleanup();

    act(() => {
      useCameraStore.setState({
        overlayState: {
          selected_camera_id: 'cam-1',
          frame,
          calibration: null,
          alignment: null,
          overlay_ready: false,
        },
        draftOverlayTransform: manualAlignment.transform,
        overlayAdjustMode: false,
        overlayDraftDirty: false,
      });
    });
    render(<CameraOverlayStatus />);
    expect(screen.getByText('Overlay: Preview fitted to bed')).toBeDefined();
    expect(screen.getByText('Camera Mapping: none')).toBeDefined();
    cleanup();

    act(() => {
      useCameraStore.setState({ overlayAdjustMode: true, overlayDraftDirty: false });
    });
    render(<CameraOverlayStatus />);
    expect(screen.getByText('Overlay: Adjusting overlay')).toBeDefined();
    cleanup();

    act(() => {
      useCameraStore.setState({ overlayAdjustMode: true, overlayDraftDirty: true });
    });
    render(<CameraOverlayStatus />);
    expect(screen.getByText('Overlay: Unsaved changes')).toBeDefined();
    cleanup();

    act(() => {
      useCameraStore.setState({
        alignment: manualAlignment,
        overlayState: {
          selected_camera_id: 'cam-1',
          frame,
          calibration: null,
          alignment: manualAlignment,
          overlay_ready: true,
        },
        draftOverlayTransform: null,
        overlayAdjustMode: false,
        overlayDraftDirty: false,
      });
    });
    render(<CameraOverlayStatus />);
    expect(screen.getByText('Overlay: Saved alignment')).toBeDefined();
    expect(screen.getByText('Alignment: Manual')).toBeDefined();
    act(() => useCameraStore.setState({
      alignmentPreview: {
        frameId: frame.handle_id,
        alignment: { ...manualAlignment, source: 'pattern', quality_score: 0.88 },
      },
    }));
    expect(screen.getByText('Overlay: Unsaved changes')).toBeDefined();
    expect(screen.getByText('Alignment: 88%')).toBeDefined();
  });

  it('reports a saved camera mapping when it is the active overlay transform', () => {
    act(() => {
      useCameraStore.setState({
        calibration: savedMapping,
        alignment: null,
        overlayState: {
          selected_camera_id: 'cam-1',
          frame,
          calibration: savedMapping,
          alignment: null,
          overlay_ready: true,
        },
        draftOverlayTransform: null,
        overlayAdjustMode: false,
        overlayDraftDirty: false,
      });
    });

    render(<CameraOverlayStatus />);

    expect(screen.getByText('Overlay: Camera Mapping')).toBeDefined();
    expect(screen.getByText('Camera Mapping: 98%')).toBeDefined();
    expect(screen.getByText('Alignment: none')).toBeDefined();
  });

  it('treats a saved camera mapping as the base for overlay adjustment', () => {
    act(() => {
      useCameraStore.setState({
        calibration: savedMapping,
        alignment: null,
        overlayState: {
          selected_camera_id: 'cam-1',
          frame,
          calibration: savedMapping,
          alignment: null,
          overlay_ready: true,
        },
        draftOverlayTransform: null,
        overlayDraftDirty: false,
      });
    });

    render(<CameraOverlaySetupControls controlsEnabled />);

    expect((screen.getByText('Adjust Overlay') as HTMLButtonElement).disabled).toBe(false);
    expect((screen.getByText('Save Alignment') as HTMLButtonElement).disabled).toBe(true);
    expect(screen.queryByText('Discard Preview')).toBeNull();
  });

  it('shows Discard Preview only for unsaved preview drafts', () => {
    act(() => {
      useProjectStore.setState({
        project: makeProject({
          workspace: { bed_width_mm: 200, bed_height_mm: 100, origin: 'top_left' },
        }),
      });
    });
    act(() => {
      useCameraStore.setState({
        overlayState: {
          selected_camera_id: 'cam-1',
          frame,
          calibration: null,
          alignment: null,
          overlay_ready: false,
        },
        draftOverlayTransform: manualAlignment.transform,
        beginOverlayAdjust: vi.fn(),
        exitOverlayAdjust: vi.fn(),
        fitDraftOverlayToWorkspace: vi.fn(),
        saveDraftAlignment: vi.fn(),
        discardDraftOverlay: vi.fn(),
      });
    });

    const { rerender } = render(<CameraOverlaySetupControls controlsEnabled />);
    expect(screen.getByText('Adjust Overlay')).toBeDefined();
    expect(screen.getByText('Fit to Bed')).toBeDefined();
    expect(screen.getByText('Save Alignment')).toBeDefined();
    expect(screen.getByText('Discard Preview')).toBeDefined();
    act(() => useCameraStore.setState({
      alignmentPreview: { frameId: frame.handle_id, alignment: manualAlignment },
    }));
    for (const name of ['Adjust Overlay', 'Fit to Bed', 'Save Alignment', 'Discard Preview']) {
      expect(screen.getByRole<HTMLButtonElement>('button', { name }).disabled).toBe(true);
    }
    act(() => useCameraStore.setState({ alignmentPreview: null }));
    expect(screen.getByRole<HTMLButtonElement>('button', { name: 'Adjust Overlay' }).disabled).toBe(false);

    act(() => {
      useCameraStore.setState({
        alignment: manualAlignment,
        overlayState: {
          selected_camera_id: 'cam-1',
          frame,
          calibration: null,
          alignment: manualAlignment,
          overlay_ready: true,
        },
      });
    });
    rerender(<CameraOverlaySetupControls controlsEnabled />);

    expect(screen.queryByText('Discard Preview')).toBeNull();
  });

  it('shows Preview fitted to bed and enables preview actions when frame dimensions mismatch saved alignment', () => {
    const savedFor3264 = {
      ...manualAlignment,
      image_width_px: 3264,
      image_height_px: 2448,
    };
    act(() => {
      useProjectStore.setState({
        project: makeProject({
          workspace: { bed_width_mm: 200, bed_height_mm: 100, origin: 'top_left' },
        }),
      });
      useCameraStore.setState({
        alignment: savedFor3264,
        overlayState: {
          selected_camera_id: 'cam-1',
          frame,
          calibration: null,
          alignment: savedFor3264,
          overlay_ready: false,
        },
        draftOverlayTransform: { scale: 2, rotation_deg: 0, translation_x: 0, translation_y: 0 },
        overlayAdjustMode: false,
        overlayDraftDirty: false,
      });
    });

    render(
      <>
        <CameraOverlayStatus />
        <CameraOverlaySetupControls controlsEnabled />
      </>,
    );

    expect(screen.getByText('Overlay: Preview fitted to bed')).toBeDefined();
    expect((screen.getByRole('button', { name: 'Save Alignment' }) as HTMLButtonElement).disabled).toBe(false);
    expect(screen.getByRole('button', { name: 'Discard Preview' })).toBeDefined();
  });
});

describe('Material thickness', () => {
  const patternAlignment = (surface_height_mm?: number) => ({
    ...manualAlignment,
    source: 'pattern' as const,
    pattern_fit: {
      lens: { kind: 'pinhole' as const, focal_px: [500, 500], center_px: [50, 25], distortion: [0, 0, 0, 0, 0] },
      pose: { rotation: [Math.PI, 0, 0], translation_mm: [-50, 25, 400] },
      measured_area_mm: [10, 10, 80, 30],
      typical_error_mm: 0.1,
      worst_error_mm: 0.3,
      point_count: 81,
      ...(surface_height_mm === undefined ? {} : { surface_height_mm }),
    },
  });

  it('is left out with no alignment and switched off for one not made from a pattern', () => {
    const { rerender } = render(<CameraOverlayControls />);
    expect(screen.queryByText(/Material thickness/)).toBeNull();

    act(() => useCameraStore.setState({ alignment: manualAlignment as never }));
    rerender(<CameraOverlayControls />);
    expect((screen.getByRole('spinbutton') as HTMLInputElement).disabled).toBe(true);
    expect(screen.getByText('Needs a camera line-up made from a lasered pattern.')).toBeTruthy();
  });

  it('saves the typed thickness in millimetres when the field is left', async () => {
    vi.useFakeTimers();
    const setMaterialThickness = vi.fn().mockResolvedValue(true);
    act(() => useCameraStore.setState({ alignment: patternAlignment() as never, setMaterialThickness }));
    render(<CameraOverlayControls />);
    const field = screen.getByRole('spinbutton') as HTMLInputElement;
    expect(field.disabled).toBe(false);
    expect(field.value).toBe('0');
    expect(screen.queryByText(/An estimate/)).toBeNull();

    fireEvent.change(field, { target: { value: '20' } });
    expect(setMaterialThickness).not.toHaveBeenCalled();
    fireEvent.blur(field);
    // Changes that follow quickly, as from a held arrow, are saved once.
    fireEvent.change(field, { target: { value: '25' } });
    fireEvent.blur(field);
    expect(setMaterialThickness).not.toHaveBeenCalled();
    await act(async () => { vi.advanceTimersByTime(300); });
    expect(setMaterialThickness).toHaveBeenCalledTimes(1);
    expect(setMaterialThickness).toHaveBeenCalledWith(25);
    vi.useRealTimers();
  });

  it('saves a thickness still waiting when the panel closes', async () => {
    vi.useFakeTimers();
    const setMaterialThickness = vi.fn().mockResolvedValue(true);
    act(() => useCameraStore.setState({ alignment: patternAlignment() as never, setMaterialThickness }));
    const { unmount } = render(<CameraOverlayControls />);
    const field = screen.getByRole('spinbutton') as HTMLInputElement;
    fireEvent.change(field, { target: { value: '12' } });
    fireEvent.blur(field);
    unmount();
    expect(setMaterialThickness).toHaveBeenCalledTimes(1);
    expect(setMaterialThickness).toHaveBeenCalledWith(12);
    await act(async () => { vi.advanceTimersByTime(300); });
    expect(setMaterialThickness).toHaveBeenCalledTimes(1);
    vi.useRealTimers();
  });

  it('drops a thickness still waiting when the camera changes as the panel closes', async () => {
    vi.useFakeTimers();
    const setMaterialThickness = vi.fn().mockResolvedValue(true);
    act(() => useCameraStore.setState({
      alignment: patternAlignment() as never, setMaterialThickness, selectedCameraId: 'camera-a',
    }));
    const { unmount } = render(<CameraOverlayControls />);
    const field = screen.getByRole('spinbutton') as HTMLInputElement;
    fireEvent.change(field, { target: { value: '12' } });
    fireEvent.blur(field);
    act(() => {
      useCameraStore.setState({ selectedCameraId: 'camera-b' });
      unmount();
    });
    await act(async () => { vi.advanceTimersByTime(300); });
    expect(setMaterialThickness).not.toHaveBeenCalled();
    vi.useRealTimers();
  });

  it('drops a thickness still waiting when another camera is selected', async () => {
    vi.useFakeTimers();
    const setMaterialThickness = vi.fn().mockResolvedValue(true);
    act(() => useCameraStore.setState({
      alignment: patternAlignment() as never, setMaterialThickness, selectedCameraId: 'camera-a',
    }));
    render(<CameraOverlayControls />);
    const field = screen.getByRole('spinbutton') as HTMLInputElement;
    fireEvent.change(field, { target: { value: '12' } });
    fireEvent.blur(field);
    act(() => useCameraStore.setState({ selectedCameraId: 'camera-b' }));
    await act(async () => { vi.advanceTimersByTime(300); });
    expect(setMaterialThickness).not.toHaveBeenCalled();
    vi.useRealTimers();
  });

  it('is left out for a laser whose camera moves with its focus', () => {
    act(() => useCameraStore.setState({
      alignment: { ...patternAlignment(), centered_bed_mm: [110, 110] } as never,
    }));
    render(<CameraOverlayControls />);
    expect(screen.queryByRole('spinbutton')).toBeNull();
  });

  it('uses the camera distance setting independently of the field origin', () => {
    const alignment = patternAlignment();
    act(() => useCameraStore.setState({ alignment: {
      ...alignment, centered_bed_mm: [110, 110],
      pattern_fit: { ...alignment.pattern_fit, constant_working_distance: false },
    } as never }));
    render(<CameraOverlayControls />);
    expect(screen.getByRole('spinbutton')).toBeTruthy();
    act(() => useCameraStore.setState({ alignment: {
      ...alignment, pattern_fit: { ...alignment.pattern_fit, constant_working_distance: true },
    } as never }));
    expect(screen.queryByRole('spinbutton')).toBeNull();
  });

  it('shows the saved thickness and says it is an estimate', () => {
    const setMaterialThickness = vi.fn().mockResolvedValue(true);
    act(() => useCameraStore.setState({ alignment: patternAlignment(12.5) as never, setMaterialThickness }));
    render(<CameraOverlayControls />);
    expect((screen.getByRole('spinbutton') as HTMLInputElement).value).toBe('12.5');
    expect(screen.getByText(/^An estimate\./)).toBeTruthy();
    // Leaving the field unchanged saves nothing.
    fireEvent.blur(screen.getByRole('spinbutton'));
    expect(setMaterialThickness).not.toHaveBeenCalled();
  });
});

describe('CameraStillPreview', () => {
  it('shows the capture placed on the work area, the same as the canvas', () => {
    const drawImage = vi.fn();
    const context = new Proxy({ drawImage } as Record<string, unknown>, {
      get: (target, key: string) => target[key] ?? (target[key] = vi.fn()),
    });
    vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(context as never);
    useProjectStore.setState({ project: makeProject({
      workspace: { ...makeProject().workspace, bed_width_mm: 200, bed_height_mm: 100 },
    }) });
    useCameraStore.setState({ overlayState: {
      selected_camera_id: 'cam-1', frame, calibration: null, overlay_ready: true,
      alignment: { ...manualAlignment, image_width_px: 100, image_height_px: 50 },
    } });
    render(<CameraStillPreview frame={frame} />);
    const photo = screen.getByRole('img', { hidden: true, name: 'Latest camera capture' });
    Object.defineProperties(photo, { complete: { value: true }, naturalWidth: { value: 100 } });
    fireEvent.load(photo);
    const picture = screen.getByRole('img', { name: 'Latest camera capture' }) as HTMLCanvasElement;
    expect(picture.tagName).toBe('CANVAS');
    expect(picture.width / picture.height).toBeCloseTo(2);
    expect(drawImage.mock.calls[0].slice(1)).toEqual([0, 0, 100, 50]);
    act(() => useCameraStore.setState({ alignmentPreview: {
      frameId: frame.handle_id,
      alignment: { ...manualAlignment, transform: { ...manualAlignment.transform, translation_x: 42 } },
    } }));
    expect(context.translate).toHaveBeenCalledWith(42, 0);
    vi.restoreAllMocks();
  });

  it('shows the capture as taken when the camera has no saved placement', () => {
    useCameraStore.setState({ overlayState: {
      selected_camera_id: 'cam-1', frame, calibration: null, alignment: null, overlay_ready: false,
    } });
    render(<CameraStillPreview frame={frame} />);
    expect(screen.getByRole('img', { name: 'Latest camera capture' }).tagName).toBe('IMG');
  });

  it('rejects a saved alignment whose pixel dimensions differ from the captured frame even with matching aspect ratio', () => {
    const drawImage = vi.fn();
    const context = new Proxy({ drawImage } as Record<string, unknown>, {
      get: (target, key: string) => target[key] ?? (target[key] = vi.fn()),
    });
    vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(context as never);
    useProjectStore.setState({ project: makeProject({
      workspace: { ...makeProject().workspace, bed_width_mm: 200, bed_height_mm: 100 },
    }) });
    const frame720 = { ...frame, width_px: 1280, height_px: 720 };
    useCameraStore.setState({ overlayState: {
      selected_camera_id: 'cam-1',
      frame: frame720,
      calibration: null,
      overlay_ready: false,
      alignment: { ...manualAlignment, image_width_px: 1920, image_height_px: 1080 },
    } });
    render(<CameraStillPreview frame={frame720} />);
    const photo = screen.getByRole('img', { name: 'Latest camera capture' });
    Object.defineProperties(photo, { complete: { value: true }, naturalWidth: { value: 1280 } });
    fireEvent.load(photo);
    expect(screen.getByRole('img', { name: 'Latest camera capture' }).tagName).toBe('IMG');
    expect(drawImage).not.toHaveBeenCalled();
    vi.restoreAllMocks();
  });
});
