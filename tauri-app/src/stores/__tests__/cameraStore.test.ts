import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { captureProfileCameraFrame, claimCameraCapture, useCameraStore } from '../cameraStore';
import { makeMachineProfile } from '../../test-utils/projectFixtures';
import { useMachineStore } from '../machineStore';
import { cameraService } from '../../services/cameraService';
import { captureBrowserCameraFrame } from '../../services/browserCameraCapture';
import type {
  CameraAgentState,
  CameraAlignment,
  CameraCalibration,
  CameraFrameHandle,
} from '../../types/camera';

vi.mock('../../services/browserCameraCapture', () => ({
  captureBrowserCameraFrame: vi.fn(),
  disposeBrowserCameraSession: vi.fn(),
}));

vi.mock('../../services/cameraService', () => ({
  cameraService: {
    listDevices: vi.fn(),
    selectCamera: vi.fn(),
    getOverlayState: vi.fn(),
    getAgentState: vi.fn(),
    updateOverlayDisplay: vi.fn(),
    fitOverlayToBed: vi.fn(),
    discardOverlayDraft: vi.fn(),
    saveOverlayAlignment: vi.fn(),
    commitOverlayTransform: vi.fn(),
    registerAgentBridge: vi.fn(),
    unregisterAgentBridge: vi.fn(),
    completeCaptureRequest: vi.fn(),
    completeOverlayRenderRequest: vi.fn(),
    getCalibration: vi.fn(),
    getAlignment: vi.fn(),
    captureFrame: vi.fn(),
    saveFrame: vi.fn(),
    solveCalibration: vi.fn(),
    saveCalibration: vi.fn(),
    resetCalibration: vi.fn(),
    solveAlignment: vi.fn(),
    updateAlignment: vi.fn(),
    setMaterialThickness: vi.fn(),
    resetAlignment: vi.fn(),
  },
}));

const initialState = useCameraStore.getState();
const initialMachineState = useMachineStore.getState();

const frame: CameraFrameHandle = {
  handle_id: 'frame-1',
  file_path: '/tmp/beam-bench-camera/frame-1.png',
  width_px: 100,
  height_px: 50,
  media_type: 'image/png',
  captured_at: '2026-05-22T12:00:00Z',
};

const savedCalibration: CameraCalibration = {
  image_width_px: 100,
  image_height_px: 50,
  transform: {
    scale: 0.5,
    rotation_deg: 2,
    translation_x: 3,
    translation_y: 4,
  },
  rmse_px: 0.2,
  quality_score: 0.98,
  solved_at: '2026-05-22T12:00:00Z',
};

const solvedAlignment: CameraAlignment = {
  transform: {
    scale: 0.4,
    rotation_deg: 1,
    translation_x: 5,
    translation_y: 6,
  },
  rmse_mm: 0.1,
  quality_score: 0.99,
  solved_at: '2026-05-22T12:00:00Z',
  source: 'solved_points',
};

function agentState(overrides: Partial<CameraAgentState> = {}): CameraAgentState {
  const alignment = overrides.alignment ?? null;
  return {
    schema_version: 1,
    selected_camera_id: 'cam-1',
    frame,
    calibration: null,
    alignment,
    overlay_ready: Boolean(alignment),
    display: {
      overlay_visible: true,
      overlay_opacity: 0.4,
      draft_overlay_transform: alignment ? null : {
        scale: 2,
        rotation_deg: 0,
        translation_x: 0,
        translation_y: 0,
      },
      draft_base_transform: alignment ? null : {
        scale: 2,
        rotation_deg: 0,
        translation_x: 0,
        translation_y: 0,
      },
      draft_dirty: false,
      overlay_adjust_mode: false,
      effective_transform: alignment?.transform ?? {
        scale: 2,
        rotation_deg: 0,
        translation_x: 0,
        translation_y: 0,
      },
      status: alignment ? 'saved_alignment' : 'preview_fitted_to_bed',
    },
    latest_capture: null,
    latest_render: null,
    ...overrides,
  };
}

describe('cameraStore overlay display state', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    useMachineStore.setState({
      activeProfileId: 'profile-1',
      loadProfiles: vi.fn().mockResolvedValue(undefined),
    });
    vi.mocked(cameraService.listDevices).mockResolvedValue([]);
    vi.mocked(cameraService.updateOverlayDisplay).mockResolvedValue(agentState());
    vi.mocked(cameraService.getAgentState).mockResolvedValue(agentState());
    vi.mocked(cameraService.fitOverlayToBed).mockResolvedValue(agentState());
    vi.mocked(cameraService.discardOverlayDraft).mockResolvedValue(agentState({
      display: {
        ...agentState().display,
        draft_overlay_transform: null,
        draft_base_transform: null,
        draft_dirty: false,
        overlay_adjust_mode: false,
        effective_transform: null,
        status: 'no_alignment',
      },
    }));
    vi.mocked(cameraService.commitOverlayTransform).mockImplementation(async (transform) => agentState({
      display: {
        ...agentState().display,
        draft_overlay_transform: transform,
        effective_transform: transform,
        draft_dirty: true,
        status: 'unsaved_changes',
      },
    }));
    vi.mocked(cameraService.saveOverlayAlignment).mockResolvedValue(agentState({
      alignment: {
        transform: {
          scale: 1.5,
          rotation_deg: 5,
          translation_x: 10,
          translation_y: 12,
        },
        rmse_mm: 0,
        quality_score: 1,
        solved_at: '2026-05-22T12:00:00Z',
        source: 'manual_adjust',
      },
      display: {
        ...agentState().display,
        draft_overlay_transform: null,
        draft_base_transform: null,
        draft_dirty: false,
        overlay_adjust_mode: false,
        status: 'saved_alignment',
      },
    }));
  });

  afterEach(() => {
    vi.restoreAllMocks();
    useCameraStore.setState(initialState, true);
    useMachineStore.setState(initialMachineState, true);
  });

  it('uses confirmed display state and clamps opacity to the supported range', async () => {
    vi.mocked(cameraService.updateOverlayDisplay).mockImplementation(async (update) => agentState({
      display: {
        ...agentState().display,
        overlay_visible: update.overlayVisible ?? useCameraStore.getState().overlayVisible,
        overlay_opacity: update.overlayOpacity ?? useCameraStore.getState().overlayOpacity,
      },
    }));
    useCameraStore.getState().setOverlayVisible(true);
    await vi.waitFor(() => expect(useCameraStore.getState().overlayVisible).toBe(true));
    useCameraStore.getState().setOverlayOpacity(1.5);
    await vi.waitFor(() => expect(useCameraStore.getState().overlayOpacity).toBe(1));
    useCameraStore.getState().toggleOverlayVisible();
    await vi.waitFor(() => expect(useCameraStore.getState().overlayVisible).toBe(false));
    useCameraStore.getState().setOverlayOpacity(-0.5);
    await vi.waitFor(() => expect(useCameraStore.getState().overlayOpacity).toBe(0));
    expect(cameraService.updateOverlayDisplay).toHaveBeenCalledWith({ overlayOpacity: 1 });
    expect(cameraService.updateOverlayDisplay).toHaveBeenCalledWith({ overlayOpacity: 0 });
  });

  it('does not send overlay display changes without an active profile', () => {
    useMachineStore.setState({ activeProfileId: null });
    useCameraStore.setState({ overlayVisible: false, overlayOpacity: 0.4 });
    useCameraStore.getState().toggleOverlayVisible();
    useCameraStore.getState().setOverlayOpacity(0.9);
    expect(cameraService.updateOverlayDisplay).not.toHaveBeenCalled();
    expect(useCameraStore.getState().overlayVisible).toBe(false);
    expect(useCameraStore.getState().overlayOpacity).toBe(0.4);
  });

  it.each(['visibility', 'opacity'])('preserves confirmed %s after a failed display update', async (field) => {
    useCameraStore.setState({ overlayVisible: false, overlayOpacity: 0.4 });
    vi.mocked(cameraService.updateOverlayDisplay).mockRejectedValueOnce('display update failed');
    if (field === 'visibility') useCameraStore.getState().toggleOverlayVisible();
    else useCameraStore.getState().setOverlayOpacity(0.9);
    expect(useCameraStore.getState().overlayVisible).toBe(false);
    expect(useCameraStore.getState().overlayOpacity).toBe(0.4);
    await vi.waitFor(() => expect(useCameraStore.getState().error).toBe('display update failed'));
    expect(useCameraStore.getState().overlayVisible).toBe(false);
    expect(useCameraStore.getState().overlayOpacity).toBe(0.4);
  });

  it('shows the overlay again after updating a frame', async () => {
    vi.mocked(cameraService.captureFrame).mockResolvedValue(frame);
    vi.mocked(cameraService.getAgentState).mockResolvedValue(agentState());

    useCameraStore.setState({
      selectedCameraId: 'cam-1',
      overlayVisible: false,
      devices: [
        {
          camera_id: 'cam-1',
          display_name: 'Top Camera',
          backend_kind: 'mock_snapshot',
          available: true,
          width_px: 100,
          height_px: 80,
          status_text: 'Ready',
        },
      ],
    });

    await useCameraStore.getState().captureFrame();

    expect(cameraService.captureFrame).toHaveBeenCalledWith('cam-1');
    expect(useCameraStore.getState().overlayVisible).toBe(true);
  });

  it('stops before opening the camera if a new capture took over while listing devices', async () => {
    const refreshDevices = useCameraStore.getState().refreshDevices;
    try {
      useCameraStore.setState({
        selectedCameraId: 'missing',
        devices: [],
        refreshDevices: async () => {
          claimCameraCapture();
          useCameraStore.setState({ loading: true, captureStage: 'capturing', error: 'New capture' });
        },
      });
      await useCameraStore.getState().captureFrame();
      expect(useCameraStore.getState()).toMatchObject({ loading: true, captureStage: 'capturing' });
      expect(cameraService.captureFrame).not.toHaveBeenCalled();
    } finally {
      useCameraStore.setState({ refreshDevices });
    }
  });

  it('leaves a newer API capture in charge when a stale capture finishes', async () => {
    useCameraStore.setState({ selectedCameraId: null });
    vi.mocked(cameraService.captureFrame).mockResolvedValueOnce(frame);
    const pending = useCameraStore.getState().captureFrame();
    const ownsCapture = claimCameraCapture();
    useCameraStore.setState({ loading: true, captureStage: 'capturing' });
    await pending;
    expect(ownsCapture()).toBe(true);
    expect(useCameraStore.getState()).toMatchObject({ loading: true, captureStage: 'capturing' });
    expect(cameraService.getAgentState).not.toHaveBeenCalled();
  });

  it('releases a pending capture after a profile switch', async () => {
    const initialProfile = useMachineStore.getState().activeProfileId;
    useCameraStore.setState({ selectedCameraId: null });
    vi.mocked(cameraService.captureFrame).mockResolvedValueOnce(frame);
    try {
      const pending = useCameraStore.getState().captureFrame();
      useMachineStore.setState({ activeProfileId: 'new-profile' });
      await pending;
      expect(useCameraStore.getState()).toMatchObject({ loading: false, captureStage: 'idle' });
      expect(cameraService.getAgentState).not.toHaveBeenCalled();
    } finally {
      useMachineStore.setState({ activeProfileId: initialProfile });
    }
  });

  it('ignores a second capture request while the first capture is still running', async () => {
    let finishCapture!: (value: CameraFrameHandle) => void;
    vi.mocked(cameraService.captureFrame).mockReturnValue(new Promise((resolve) => {
      finishCapture = resolve;
    }));
    vi.mocked(cameraService.getAgentState).mockResolvedValue(agentState());
    useCameraStore.setState({
      selectedCameraId: 'cam-1',
      devices: [{
        camera_id: 'cam-1',
        display_name: 'Top Camera',
        backend_kind: 'mock_snapshot',
        available: true,
        width_px: 100,
        height_px: 50,
        status_text: 'Ready',
      }],
    });

    const firstCapture = useCameraStore.getState().captureFrame();
    const duplicateCapture = useCameraStore.getState().captureFrame();

    expect(cameraService.captureFrame).toHaveBeenCalledTimes(1);
    finishCapture(frame);
    await Promise.all([firstCapture, duplicateCapture]);
    expect(useCameraStore.getState().captureStage).toBe('success');
  });

  it('chooses the factory mode and preserves previous camera alignments', async () => {
    const profile = makeMachineProfile({ id: 'profile-1', firmware_type: 'bsl' });
    useMachineStore.setState({ profiles: [profile] });
    const device = {
      camera_id: 'cam-1', display_name: 'LP-OCM-G160U2C-J', backend_kind: 'native' as const,
      available: true, width_px: 0, height_px: 0, status_text: 'Ready',
    };
    const capture = async () => {
      await captureProfileCameraFrame(device, [device]);
      return vi.mocked(captureBrowserCameraFrame).mock.lastCall?.[2]?.size;
    };
    vi.mocked(cameraService.getOverlayState).mockResolvedValue(agentState());
    expect(await capture()).toEqual({ width: 3264, height: 2448, native: true });
    vi.mocked(cameraService.getOverlayState).mockResolvedValue(agentState({ calibration: savedCalibration }));
    expect(await capture()).toEqual({ width: 100, height: 50, native: false });
    vi.mocked(cameraService.getOverlayState).mockResolvedValue(agentState({ alignment: solvedAlignment }));
    expect(await capture()).toBeUndefined();
    useMachineStore.setState({ profiles: [makeMachineProfile({ id: profile.id, firmware_type: 'grbl' })] });
    expect(await capture()).toBeUndefined();
  });

  it('asks for the whole picture only while nothing is saved for the camera', async () => {
    useMachineStore.setState({ profiles: [makeMachineProfile({ id: 'profile-1', firmware_type: 'grbl' })] });
    const device = {
      camera_id: 'cam-1', display_name: 'Falcon Camera', backend_kind: 'native' as const,
      available: true, width_px: 0, height_px: 0, status_text: 'Ready',
    };
    const wholePicture = async (overlay: Parameters<typeof agentState>[0]) => {
      vi.mocked(cameraService.getOverlayState).mockResolvedValue(agentState(overlay));
      await captureProfileCameraFrame(device, [device]);
      return vi.mocked(captureBrowserCameraFrame).mock.lastCall?.[2]?.wholePicture;
    };
    expect(await wholePicture({})).toBe(true);
    // An alignment from before picture sizes were kept was made in widescreen.
    expect(await wholePicture({ alignment: solvedAlignment })).toBe(false);
    expect(await wholePicture({ calibration: savedCalibration })).toBe(false);
    // What is saved belongs to another camera.
    expect(await wholePicture({ selected_camera_id: 'cam-2', alignment: solvedAlignment })).toBe(true);

    const factoryCamera = { ...device, display_name: 'LP-OCM-G160U2C-J' };
    useMachineStore.setState({ profiles: [makeMachineProfile({ id: 'profile-1', firmware_type: 'bsl' })] });
    vi.mocked(cameraService.getOverlayState).mockResolvedValue(agentState());
    await captureProfileCameraFrame(factoryCamera, [factoryCamera]);
    expect(vi.mocked(captureBrowserCameraFrame).mock.lastCall?.[2]?.wholePicture).toBe(false);
  });

  it('requests saved alignment or calibration dimensions for non-BSL cameras and legacy camera IDs', async () => {
    const grblProfile = makeMachineProfile({ id: 'profile-1', firmware_type: 'grbl' });
    useMachineStore.setState({ profiles: [grblProfile] });
    const webcam = {
      camera_id: 'camera-native:uvc-046d-085c',
      legacy_camera_ids: ['camera-native:0x142220046d085c'],
      display_name: 'Logitech C922',
      backend_kind: 'native' as const,
      available: true,
      width_px: 0,
      height_px: 0,
      status_text: 'Ready',
    };
    const capture = async () => {
      await captureProfileCameraFrame(webcam, [webcam]);
      return vi.mocked(captureBrowserCameraFrame).mock.lastCall?.[2]?.size;
    };

    // Saved alignment dimensions on a non-BSL camera request non-native size
    vi.mocked(cameraService.getOverlayState).mockResolvedValue(agentState({
      selected_camera_id: webcam.camera_id,
      alignment: { ...solvedAlignment, image_width_px: 1920, image_height_px: 1080 },
    }));
    expect(await capture()).toEqual({ width: 1920, height: 1080, native: false });

    // Even 3264x2448 on a non-BSL camera stays non-native so OverconstrainedError can fall back
    vi.mocked(cameraService.getOverlayState).mockResolvedValue(agentState({
      selected_camera_id: webcam.camera_id,
      alignment: { ...solvedAlignment, image_width_px: 3264, image_height_px: 2448 },
    }));
    expect(await capture()).toEqual({ width: 3264, height: 2448, native: false });

    // Saved calibration dimensions when overlay still references a legacy_camera_id
    vi.mocked(cameraService.getOverlayState).mockResolvedValue(agentState({
      selected_camera_id: 'camera-native:0x142220046d085c',
      calibration: { ...savedCalibration, image_width_px: 1280, image_height_px: 960 },
    }));
    expect(await capture()).toEqual({ width: 1280, height: 960, native: false });

    // No saved calibration or alignment on a non-BSL camera uses default capture size
    vi.mocked(cameraService.getOverlayState).mockResolvedValue(agentState({
      selected_camera_id: webcam.camera_id,
      calibration: null,
      alignment: null,
    }));
    expect(await capture()).toBeUndefined();
  });

  it('reports native capture stages while saving a new image', async () => {
    vi.mocked(captureBrowserCameraFrame).mockImplementation(async (_device, _devices, options) => {
      options?.onStage?.('opening');
      options?.onStage?.('warming');
      options?.onStage?.('capturing');
      return {
        imageData: new Uint8Array([1, 2, 3]),
        widthPx: 1280,
        heightPx: 720,
        mediaType: 'image/png',
      };
    });
    vi.mocked(cameraService.saveFrame).mockResolvedValue(frame);
    vi.mocked(cameraService.getAgentState).mockResolvedValue(agentState());
    useCameraStore.setState({
      selectedCameraId: 'cam-1',
      devices: [{
        camera_id: 'cam-1',
        display_name: 'Top Camera',
        backend_kind: 'native',
        available: true,
        width_px: 1280,
        height_px: 720,
        status_text: 'Ready',
      }],
    });

    await useCameraStore.getState().captureFrame();

    expect(cameraService.saveFrame).toHaveBeenCalledWith(
      'cam-1',
      new Uint8Array([1, 2, 3]),
      1280,
      720,
      'image/png',
    );
    expect(useCameraStore.getState().captureStage).toBe('success');
    expect(useCameraStore.getState().loading).toBe(false);
  });

  it('looks for cameras first when the camera panel was never opened', async () => {
    const device = { camera_id: 'cam-1', display_name: 'USB Camera', backend_kind: 'native' as const,
      available: true, width_px: 0, height_px: 0, status_text: 'Ready', legacy_camera_ids: ['old-cam'] };
    vi.mocked(cameraService.listDevices).mockResolvedValue([device]);
    vi.mocked(cameraService.getOverlayState).mockResolvedValue(agentState());
    vi.mocked(cameraService.saveFrame).mockResolvedValue(frame);
    vi.mocked(captureBrowserCameraFrame).mockResolvedValue({
      imageData: new Uint8Array([1]), widthPx: 100, heightPx: 50, mediaType: 'image/png',
    });
    // Looking for cameras also swaps the saved old ID for the current one.
    useCameraStore.setState({ devices: [], selectedCameraId: 'gone-cam' });

    await useCameraStore.getState().captureFrame();

    expect(cameraService.captureFrame).not.toHaveBeenCalled();
    expect(vi.mocked(cameraService.saveFrame).mock.lastCall?.[0]).toBe('cam-1');
    expect(useCameraStore.getState()).toMatchObject({ loading: false, captureStage: 'success' });
  });

  it('stops with one message and the old picture when looking for cameras fails', async () => {
    vi.mocked(cameraService.listDevices).mockRejectedValue('camera list failed');
    useCameraStore.setState({ devices: [], selectedCameraId: 'cam-1', overlayState: {
      selected_camera_id: 'cam-1', frame, calibration: null, alignment: null, overlay_ready: false,
    } });

    await useCameraStore.getState().captureFrame();

    expect(cameraService.captureFrame).not.toHaveBeenCalled();
    expect(useCameraStore.getState()).toMatchObject({
      loading: false, captureStage: 'error', error: 'camera list failed', overlayState: { frame },
    });
  });

  it('captures the selected Linux camera natively without requesting a browser portal', async () => {
    vi.spyOn(navigator, 'platform', 'get').mockReturnValue('Linux x86_64');
    vi.mocked(cameraService.captureFrame).mockResolvedValue(frame);
    useCameraStore.setState({
      selectedCameraId: 'camera-native:2',
      devices: [{ camera_id: 'camera-native:2', display_name: 'USB Camera',
        backend_kind: 'native', available: true, width_px: 0, height_px: 0, status_text: 'Ready' }],
    });

    await useCameraStore.getState().captureFrame();

    expect(cameraService.captureFrame).toHaveBeenCalledWith('camera-native:2');
    expect(captureBrowserCameraFrame).not.toHaveBeenCalled();
    expect(cameraService.saveFrame).not.toHaveBeenCalled();
    expect(useCameraStore.getState().captureStage).toBe('success');
  });

  it('preserves the last overlay and real Linux device error when native capture fails', async () => {
    vi.spyOn(navigator, 'platform', 'get').mockReturnValue('Linux x86_64');
    vi.mocked(cameraService.captureFrame).mockRejectedValue('Failed to open native camera: Permission denied');
    useCameraStore.setState({ selectedCameraId: 'camera-native:2', overlayState: {
      selected_camera_id: 'camera-native:2', frame, calibration: null, alignment: null, overlay_ready: false,
    } });

    await useCameraStore.getState().captureFrame();

    expect(captureBrowserCameraFrame).not.toHaveBeenCalled();
    expect(useCameraStore.getState().overlayState?.frame).toEqual(frame);
    expect(useCameraStore.getState().error).toBe('Failed to open native camera: Permission denied');
    expect(useCameraStore.getState().loading).toBe(false);
  });

  it('keeps the last good overlay when a replacement capture fails', async () => {
    const existingState = agentState();
    vi.mocked(captureBrowserCameraFrame).mockRejectedValue(
      new Error('Timed out waiting for camera frame.'),
    );
    useCameraStore.setState({
      selectedCameraId: 'cam-1',
      overlayState: {
        selected_camera_id: existingState.selected_camera_id,
        frame: existingState.frame,
        calibration: existingState.calibration,
        alignment: existingState.alignment,
        overlay_ready: existingState.overlay_ready,
      },
      devices: [{
        camera_id: 'cam-1',
        display_name: 'Top Camera',
        backend_kind: 'native',
        available: true,
        width_px: 1280,
        height_px: 720,
        status_text: 'Ready',
      }],
    });

    await useCameraStore.getState().captureFrame();

    expect(cameraService.saveFrame).not.toHaveBeenCalled();
    expect(useCameraStore.getState().overlayState?.frame).toEqual(frame);
    expect(useCameraStore.getState().captureStage).toBe('error');
    expect(useCameraStore.getState().error).toContain('Timed out waiting for camera frame');
  });

  it('creates a fitted draft overlay after capture when no saved alignment exists', async () => {
    vi.mocked(cameraService.captureFrame).mockResolvedValue(frame);
    vi.mocked(cameraService.getAgentState).mockResolvedValue(agentState());
    useCameraStore.setState({
      selectedCameraId: 'cam-1',
      devices: [{
        camera_id: 'cam-1',
        display_name: 'Top Camera',
        backend_kind: 'mock_snapshot',
        available: true,
        width_px: 100,
        height_px: 50,
        status_text: 'Ready',
      }],
    });

    await useCameraStore.getState().captureFrame({
      bed_width_mm: 200,
      bed_height_mm: 100,
      origin: 'top_left',
    });

    expect(useCameraStore.getState().draftOverlayTransform).toEqual({
      scale: 2,
      rotation_deg: 0,
      translation_x: 0,
      translation_y: 0,
    });
    expect(useCameraStore.getState().overlayDraftDirty).toBe(false);
  });

  it('does not replace a saved alignment with auto-fit after capture', async () => {
    const savedAlignment = {
      transform: {
        scale: 0.5,
        rotation_deg: 10,
        translation_x: 4,
        translation_y: 8,
      },
      rmse_mm: 0.1,
      quality_score: 0.9,
      solved_at: '2026-05-22T12:00:00Z',
      source: 'solved_points' as const,
    };
    vi.mocked(cameraService.captureFrame).mockResolvedValue(frame);
    vi.mocked(cameraService.getAgentState).mockResolvedValue(agentState({
      alignment: savedAlignment,
      overlay_ready: true,
      display: {
        ...agentState({ alignment: savedAlignment }).display,
        draft_overlay_transform: null,
        draft_base_transform: null,
        effective_transform: savedAlignment.transform,
        status: 'saved_alignment',
      },
    }));
    useCameraStore.setState({
      selectedCameraId: 'cam-1',
      alignment: savedAlignment,
      devices: [{
        camera_id: 'cam-1',
        display_name: 'Top Camera',
        backend_kind: 'mock_snapshot',
        available: true,
        width_px: 100,
        height_px: 50,
        status_text: 'Ready',
      }],
    });

    await useCameraStore.getState().captureFrame({
      bed_width_mm: 200,
      bed_height_mm: 100,
      origin: 'top_left',
    });

    expect(useCameraStore.getState().draftOverlayTransform).toBeNull();
    expect(useCameraStore.getState().alignment).toEqual(savedAlignment);
  });

  it('saves manual draft alignment and exits adjustment state', async () => {
    useCameraStore.setState({
      selectedCameraId: 'cam-1',
      draftOverlayTransform: {
        scale: 1.5,
        rotation_deg: 5,
        translation_x: 10,
        translation_y: 12,
      },
      overlayAdjustMode: true,
      overlayDraftDirty: true,
    });

    await useCameraStore.getState().saveDraftAlignment();

    expect(cameraService.commitOverlayTransform).toHaveBeenCalledWith({
      scale: 1.5,
      rotation_deg: 5,
      translation_x: 10,
      translation_y: 12,
    });
    expect(cameraService.saveOverlayAlignment).toHaveBeenCalled();
    expect(useCameraStore.getState().overlayAdjustMode).toBe(false);
    expect(useCameraStore.getState().draftOverlayTransform).toBeNull();
  });

  it('takes over the alignment saved for a material thickness', async () => {
    const raised = {
      transform: { scale: 0.4, rotation_deg: 0, translation_x: 1, translation_y: 2 },
      rmse_mm: 0.1,
      quality_score: 0.9,
      solved_at: '2026-12-11T00:00:00Z',
      source: 'pattern',
    } as CameraAlignment;
    vi.mocked(cameraService.setMaterialThickness).mockResolvedValueOnce(raised);
    vi.mocked(cameraService.getAgentState).mockResolvedValue(agentState({ alignment: raised }));
    useCameraStore.setState({ selectedCameraId: 'cam-1', overlayAdjustMode: true, overlayDraftDirty: true });

    await expect(useCameraStore.getState().setMaterialThickness(20)).resolves.toBe(true);

    expect(cameraService.setMaterialThickness).toHaveBeenCalledWith(20);
    expect(useCameraStore.getState().alignment).toEqual(raised);
    expect(useCameraStore.getState().overlayAdjustMode).toBe(false);
  });

  it('keeps the alignment when a material thickness is refused', async () => {
    vi.mocked(cameraService.setMaterialThickness).mockRejectedValueOnce(
      new Error('That is too thick for this camera line-up.'),
    );
    const before = useCameraStore.getState().alignment;

    await expect(useCameraStore.getState().setMaterialThickness(900)).resolves.toBe(false);

    expect(useCameraStore.getState().alignment).toBe(before);
  });

  it.each(['commit', 'refresh'])('keeps a newer camera drag when a previous %s finishes', async (request) => {
    const start = { scale: 1, rotation_deg: 0, translation_x: 0, translation_y: 0 };
    const next = { ...start, translation_x: 12 };
    useCameraStore.setState({ selectedCameraId: 'cam-1', overlayAdjustMode: true, draftOverlayTransform: start });
    const pending = request === 'commit'
      ? useCameraStore.getState().commitDraftOverlayTransform()
      : useCameraStore.getState().refreshOverlayState();
    useCameraStore.getState().setDraftOverlayTransform(next);
    await pending;

    expect(useCameraStore.getState().draftOverlayTransform).toEqual(next);
    expect(useCameraStore.getState().overlayAdjustMode).toBe(true);
    expect(useCameraStore.getState().overlayDraftDirty).toBe(true);
  });

  it('keeps drag transforms local until final pointer-up commit', async () => {
    useCameraStore.setState({
      selectedCameraId: 'cam-1',
      overlayAdjustMode: true,
      draftOverlayTransform: {
        scale: 1,
        rotation_deg: 0,
        translation_x: 0,
        translation_y: 0,
      },
    });

    let lastTransform = useCameraStore.getState().draftOverlayTransform!;
    for (let i = 1; i <= 60; i += 1) {
      lastTransform = {
        scale: 1 + i / 100,
        rotation_deg: i,
        translation_x: i,
        translation_y: -i,
      };
      useCameraStore.getState().setDraftOverlayTransform(lastTransform);
    }

    expect(cameraService.commitOverlayTransform).not.toHaveBeenCalled();
    expect(useCameraStore.getState().draftOverlayTransform).toEqual(lastTransform);

    await useCameraStore.getState().commitDraftOverlayTransform();

    expect(cameraService.commitOverlayTransform).toHaveBeenCalledTimes(1);
    expect(cameraService.commitOverlayTransform).toHaveBeenCalledWith(lastTransform);
    expect(useCameraStore.getState().draftOverlayTransform).toEqual(lastTransform);
  });

  it('reverts saved-alignment drafts when exiting without saving', () => {
    useCameraStore.setState({
      alignment: {
        transform: {
          scale: 0.5,
          rotation_deg: 0,
          translation_x: 1,
          translation_y: 2,
        },
        rmse_mm: 0,
        quality_score: 1,
        solved_at: '2026-05-22T12:00:00Z',
        source: 'manual_adjust',
      },
      overlayState: {
        selected_camera_id: 'cam-1',
        frame: {
          handle_id: 'frame-1',
          file_path: '/tmp/beam-bench-camera/frame-1.png',
          width_px: 100,
          height_px: 50,
          media_type: 'image/png',
          captured_at: '2026-05-22T12:00:00Z',
        },
        calibration: null,
        alignment: null,
        overlay_ready: true,
      },
    });

    useCameraStore.getState().beginOverlayAdjust({
      bed_width_mm: 200,
      bed_height_mm: 100,
      origin: 'top_left',
    });
    useCameraStore.getState().setDraftOverlayTransform({
      scale: 2,
      rotation_deg: 0,
      translation_x: 0,
      translation_y: 0,
    });
    useCameraStore.getState().exitOverlayAdjust();

    expect(useCameraStore.getState().draftOverlayTransform).toBeNull();
    expect(useCameraStore.getState().overlayDraftDirty).toBe(false);
  });

  it('starts adjustment from a saved camera mapping and reverts without saving', () => {
    useCameraStore.setState({
      calibration: savedCalibration,
      alignment: null,
      overlayState: {
        selected_camera_id: 'cam-1',
        frame,
        calibration: savedCalibration,
        alignment: null,
        overlay_ready: true,
      },
    });

    useCameraStore.getState().beginOverlayAdjust();
    expect(useCameraStore.getState().draftOverlayTransform).toEqual(savedCalibration.transform);

    useCameraStore.getState().setDraftOverlayTransform({
      scale: 2,
      rotation_deg: 0,
      translation_x: 0,
      translation_y: 0,
    });
    useCameraStore.getState().exitOverlayAdjust();

    expect(useCameraStore.getState().draftOverlayTransform).toBeNull();
    expect(useCameraStore.getState().overlayDraftDirty).toBe(false);
  });

  it('does not publish solved camera transforms before they are saved', async () => {
    vi.mocked(cameraService.solveCalibration).mockResolvedValue({
      calibration: savedCalibration,
      point_count: 3,
    });
    vi.mocked(cameraService.solveAlignment).mockResolvedValue(solvedAlignment);
    useCameraStore.setState({ calibration: null, alignment: null, selectedCameraId: 'cam-1' });

    const calibration = await useCameraStore.getState().solveCalibration('cam-1', {
      image_width_px: 100,
      image_height_px: 50,
      points: [],
    });
    const alignment = await useCameraStore.getState().solveAlignment({ points: [] });

    expect(calibration).toEqual(savedCalibration);
    expect(alignment).toEqual(solvedAlignment);
    expect(useCameraStore.getState().calibration).toBeNull();
    expect(useCameraStore.getState().alignment).toBeNull();
  });

  it('a late calibration reply never replaces the newly selected camera calibration', async () => {
    let resolve!: (value: CameraCalibration) => void;
    vi.mocked(cameraService.getCalibration).mockReturnValueOnce(new Promise((r) => { resolve = r; }));
    useCameraStore.setState({ selectedCameraId: 'cam-old', calibration: null });
    const pending = useCameraStore.getState().refreshCalibration();
    const next = { ...savedCalibration, image_width_px: 200 };
    vi.mocked(cameraService.selectCamera).mockResolvedValueOnce('cam-new');
    vi.mocked(cameraService.getAgentState).mockResolvedValueOnce(agentState({ selected_camera_id: 'cam-new', calibration: next }));
    vi.mocked(cameraService.getCalibration).mockResolvedValueOnce(next);
    vi.mocked(cameraService.getAlignment).mockResolvedValueOnce(null);
    await useCameraStore.getState().selectCamera('cam-new');
    expect(useCameraStore.getState().calibration?.image_width_px).toBe(200);
    resolve(savedCalibration);
    await pending;
    expect(useCameraStore.getState().calibration?.image_width_px).toBe(200);
  });
  it.each(['saveCalibration','resetCalibration','saveAlignment','resetAlignment'] as const)(
    'late %s completion cannot publish into another camera', async (action) => {
      vi.mocked(cameraService.saveCalibration).mockReset();
      vi.mocked(cameraService.resetCalibration).mockReset();
      vi.mocked(cameraService.updateAlignment).mockReset();
      vi.mocked(cameraService.resetAlignment).mockReset();
      let resolve!: () => void;
      const pending = new Promise<void>((r) => { resolve = r; });
      useCameraStore.setState({selectedCameraId:'cam-old',calibration:savedCalibration,alignment:solvedAlignment});
      vi.mocked(cameraService.saveCalibration).mockImplementationOnce(async () => {await pending; return savedCalibration;});
      vi.mocked(cameraService.resetCalibration).mockReturnValueOnce(pending);
      vi.mocked(cameraService.updateAlignment).mockImplementationOnce(async () => {await pending; return solvedAlignment;});
      vi.mocked(cameraService.resetAlignment).mockReturnValueOnce(pending);
      const operation = action === 'saveCalibration' ? useCameraStore.getState().saveCalibration('cam-old',savedCalibration)
        : action === 'saveAlignment' ? useCameraStore.getState().saveAlignment(solvedAlignment)
        : useCameraStore.getState()[action]();
      const nextCalibration = {...savedCalibration,image_width_px:200};
      const nextAlignment = {...solvedAlignment,rmse_mm:0.5};
      vi.mocked(cameraService.selectCamera).mockResolvedValueOnce('cam-new');
      vi.mocked(cameraService.getAgentState).mockResolvedValueOnce(agentState({selected_camera_id:'cam-new',calibration:nextCalibration,alignment:nextAlignment}));
      vi.mocked(cameraService.getCalibration).mockResolvedValueOnce(nextCalibration);
      vi.mocked(cameraService.getAlignment).mockResolvedValueOnce(nextAlignment);
      await useCameraStore.getState().selectCamera('cam-new');
      vi.mocked(cameraService.getAgentState).mockClear();
      resolve();
      await operation;
      expect(useCameraStore.getState().calibration).toEqual(nextCalibration);
      expect(useCameraStore.getState().alignment).toEqual(nextAlignment);
      expect(cameraService.getAgentState).not.toHaveBeenCalled();
    },
  );

  it('profile replacement discards an old calibration save even with the same camera ID', async () => {
    const initialProfile = useMachineStore.getState().activeProfileId;
    let resolve!: (value:CameraCalibration) => void;
    useMachineStore.setState({activeProfileId:'old-profile'});
    vi.mocked(cameraService.saveCalibration).mockReturnValueOnce(new Promise(r => {resolve=r;}));
    useCameraStore.setState({selectedCameraId:'cam-1',calibration:savedCalibration});
    const saving = useCameraStore.getState().saveCalibration('cam-1',savedCalibration);
    const next = {...savedCalibration,image_width_px:200};
    useMachineStore.setState({activeProfileId:'new-profile'});
    useCameraStore.setState({calibration:next});
    try {
      resolve(savedCalibration);
      await saving;
      expect(useCameraStore.getState().calibration).toEqual(next);
    } finally {useMachineStore.setState({activeProfileId:initialProfile});}
  });

  it('refreshDevices syncs reconciled canonical selectedCameraId and reloads profiles when it changes', async () => {
    const loadProfiles = vi.fn().mockResolvedValue(undefined);
    useMachineStore.setState({ activeProfileId: 'profile-1', loadProfiles });
    const reconciledDevice = {
      camera_id: 'camera-native:uvc-0c45-636d',
      legacy_camera_ids: ['camera-native:0x1422200c45636d'],
      display_name: 'LP-OCM-G160U2C-J',
      backend_kind: 'native' as const,
      available: true,
      width_px: 3264,
      height_px: 2448,
      status_text: 'Ready',
    };
    useCameraStore.setState({
      selectedCameraId: 'camera-native:0x1422200c45636d',
      devices: [],
    });
    vi.mocked(cameraService.listDevices).mockResolvedValueOnce([reconciledDevice]);
    vi.mocked(cameraService.getAgentState).mockResolvedValueOnce(
      agentState({ selected_camera_id: 'camera-native:uvc-0c45-636d' }),
    );

    await useCameraStore.getState().refreshDevices();

    expect(useCameraStore.getState().devices).toEqual([reconciledDevice]);
    expect(useCameraStore.getState().selectedCameraId).toBe('camera-native:uvc-0c45-636d');
    expect(loadProfiles).toHaveBeenCalledTimes(1);
  });

  it('syncs machineStore profiles after camera mutations', async () => {
    const loadProfiles = vi.fn().mockResolvedValue(undefined);
    useMachineStore.setState({ activeProfileId: 'profile-1', loadProfiles });
    vi.mocked(cameraService.selectCamera).mockResolvedValue('cam-1');
    vi.mocked(cameraService.getCalibration).mockResolvedValue(null);
    vi.mocked(cameraService.getAlignment).mockResolvedValue(null);
    vi.mocked(cameraService.updateAlignment).mockResolvedValue(solvedAlignment);
    vi.mocked(cameraService.resetAlignment).mockResolvedValue(undefined);

    await useCameraStore.getState().selectCamera('cam-1');
    expect(loadProfiles).toHaveBeenCalledTimes(1);

    await useCameraStore.getState().saveAlignment(solvedAlignment);
    expect(loadProfiles).toHaveBeenCalledTimes(2);

    await useCameraStore.getState().resetAlignment();
    expect(loadProfiles).toHaveBeenCalledTimes(3);
  });

  it('uses raw frame dimensions and preview draft instead of mismatched saved alignment during adjust/fit/discard', () => {
    const mismatchedAlignment: CameraAlignment = {
      ...solvedAlignment,
      image_width_px: 3264,
      image_height_px: 2448,
      image_warp: {
        output_width_px: 2000,
        output_height_px: 1500,
        homography: [1, 0, 0, 0, 1, 0, 0, 0, 1],
        radial_coefficient: 0,
      },
    };
    const previewDraft = { scale: 2, rotation_deg: 0, translation_x: 0, translation_y: 0 };
    useCameraStore.setState({
      selectedCameraId: 'cam-1',
      alignment: mismatchedAlignment,
      draftOverlayTransform: previewDraft,
      draftOverlayBaseTransform: previewDraft,
      overlayState: {
        selected_camera_id: 'cam-1',
        frame, // 100x50
        calibration: null,
        alignment: mismatchedAlignment,
        overlay_ready: false,
      },
    });

    useCameraStore.getState().fitDraftOverlayToWorkspace({
      bed_width_mm: 200,
      bed_height_mm: 100,
      origin: 'top_left',
    });
    // Raw 100x50 frame fits 200x100 bed with scale 2 (not 2000x1500 warp scale 0.0667)
    expect(useCameraStore.getState().draftOverlayTransform).toEqual({
      scale: 2,
      rotation_deg: 0,
      translation_x: 0,
      translation_y: 0,
    });
    expect(useCameraStore.getState().overlayDraftDirty).toBe(false);

    useCameraStore.getState().discardDraftOverlay();
    expect(useCameraStore.getState().draftOverlayTransform).toBeNull();
  });

});

describe('cameraStore measured area after a pattern line-up is saved', () => {
  const pattern: CameraAlignment = {
    transform: { scale: 0.3, rotation_deg: 0, translation_x: 0, translation_y: 0 },
    rmse_mm: 0.2,
    quality_score: 0.9,
    solved_at: '2026-12-11T12:00:00Z',
    source: 'pattern',
    centered_bed_mm: [170, 170],
    pattern_fit: {
      lens: { kind: 'pinhole', focal_px: [600, 600], center_px: [640, 480], distortion: [0, 0, 0, 0, 0] },
      pose: { rotation: [0, 0, 0], translation_mm: [0, 0, 300] },
      measured_area_mm: [12, 18, 140, 120],
      typical_error_mm: 0.2,
      worst_error_mm: 0.6,
      point_count: 63,
    },
  };
  const other: CameraAlignment = {
    ...pattern,
    centered_bed_mm: null,
    pattern_fit: { ...pattern.pattern_fit!, measured_area_mm: [1, 2, 3, 4] },
  };

  beforeEach(() => vi.useFakeTimers());
  afterEach(() => {
    vi.useRealTimers();
    useCameraStore.setState(initialState, true);
  });

  it('stays on the canvas for about 15 seconds, then goes', () => {
    useCameraStore.getState().lingerMeasuredArea(pattern);
    expect(useCameraStore.getState().measuredArea).toEqual([12, 18, 140, 120]);
    expect(useCameraStore.getState().measuredAreaField).toEqual([170, 170]);
    expect(useCameraStore.getState().measuredAreaLingers).toBe(true);
    vi.advanceTimersByTime(14_999);
    expect(useCameraStore.getState().measuredArea).not.toBeNull();
    vi.advanceTimersByTime(1);
    expect(useCameraStore.getState().measuredArea).toBeNull();
    expect(useCameraStore.getState().measuredAreaField).toBeNull();
    expect(useCameraStore.getState().measuredAreaLingers).toBe(false);
  });

  it('goes at the next press on the canvas, while a shown result stays', () => {
    useCameraStore.getState().lingerMeasuredArea(pattern);
    useCameraStore.getState().endLingeringMeasuredArea();
    expect(useCameraStore.getState().measuredArea).toBeNull();

    // A result shown in the dialog is not put away by the canvas.
    useCameraStore.getState().showMeasuredArea(other);
    useCameraStore.getState().endLingeringMeasuredArea();
    expect(useCameraStore.getState().measuredArea).toEqual([1, 2, 3, 4]);
    expect(useCameraStore.getState().measuredAreaLingers).toBe(false);
  });

  it('a newer outline is not cleared by the older timer', () => {
    useCameraStore.getState().lingerMeasuredArea(pattern);
    vi.advanceTimersByTime(10_000);
    useCameraStore.getState().showMeasuredArea(other);
    vi.advanceTimersByTime(10_000);
    expect(useCameraStore.getState().measuredArea).toEqual([1, 2, 3, 4]);

    useCameraStore.getState().lingerMeasuredArea(pattern);
    vi.advanceTimersByTime(10_000);
    useCameraStore.getState().lingerMeasuredArea(other);
    vi.advanceTimersByTime(10_000);
    expect(useCameraStore.getState().measuredArea).toEqual([1, 2, 3, 4]);
    vi.advanceTimersByTime(5_000);
    expect(useCameraStore.getState().measuredArea).toBeNull();
  });
});
