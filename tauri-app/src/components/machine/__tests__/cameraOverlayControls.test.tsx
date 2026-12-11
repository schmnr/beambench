import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import {
  CameraCaptureActions,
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
  it('shows manual focus instructions only with the G3 camera and BSL profile selected', () => {
    const initial = useMachineStore.getState();
    const profile = makeMachineProfile({ firmware_type: 'bsl' });
    try {
      useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id });
      useCameraStore.setState({ selectedCameraId: 'g3', devices: [{
        camera_id: 'g3', display_name: 'LP-OCM-G160U2C-J', backend_kind: 'native',
        available: true, width_px: 3264, height_px: 2448, status_text: 'Ready',
      }] });
      render(<CameraCaptureActions controlsEnabled onRescan={vi.fn()} onCapture={vi.fn()} />);
      const hint = /red and blue dots overlap/i;
      expect(screen.getByText(hint)).toBeDefined();
      act(() => useCameraStore.setState({ selectedCameraId: null }));
      expect(screen.queryByText(hint)).toBeNull();
      act(() => {
        useMachineStore.setState({ activeProfileId: null });
        useCameraStore.setState({ selectedCameraId: 'g3' });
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
    fireEvent.load(screen.getByRole('img', { hidden: true, name: 'Latest camera capture' }));
    const picture = screen.getByRole('img', { name: 'Latest camera capture' }) as HTMLCanvasElement;
    expect(picture.tagName).toBe('CANVAS');
    expect(picture.width / picture.height).toBeCloseTo(2);
    expect(drawImage.mock.calls[0].slice(1)).toEqual([0, 0, 100, 50]);
    vi.restoreAllMocks();
  });

  it('shows the capture as taken when the camera has no saved placement', () => {
    useCameraStore.setState({ overlayState: {
      selected_camera_id: 'cam-1', frame, calibration: null, alignment: null, overlay_ready: false,
    } });
    render(<CameraStillPreview frame={frame} />);
    expect(screen.getByRole('img', { name: 'Latest camera capture' }).tagName).toBe('IMG');
  });
});
