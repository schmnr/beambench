import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { CameraContent } from '../CameraContent';
import { useCameraStore } from '../../../stores/cameraStore';
import { useMachineStore } from '../../../stores/machineStore';
import { makeMachineProfile } from '../../../test-utils/projectFixtures';
import { chooseOptionByValue, selectedOptionLabel } from '../../../test-utils/selectHelpers';

import { openBrowserCameraMonitor } from '../../../services/browserCameraCapture';
import { cameraService } from '../../../services/cameraService';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null) }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));
vi.mock('../../../services/cameraFrameAsset', () => ({
  cameraFrameAssetUrl: (path: string) => `asset://${path}`,
}));
vi.mock('../../../services/browserCameraCapture', () => ({
  openBrowserCameraMonitor: vi.fn(async (_device, _devices, _owner, _mode, player) => {
    await player.play();
    return { getVideoTracks: () => [] };
  }),
}));

const initialCameraState = useCameraStore.getState();
const initialMachineState = useMachineStore.getState();

afterEach(() => {
  cleanup();
  act(() => {
    useCameraStore.setState(initialCameraState, true);
    useMachineStore.setState(initialMachineState, true);
  });
});

function setUp(devices: ReturnType<typeof useCameraStore.getState>['devices'], selectedCameraId: string | null = null) {
  const profile = makeMachineProfile();
  const actions = {
    refreshDevices: vi.fn().mockResolvedValue(undefined),
    refreshOverlayState: vi.fn().mockResolvedValue(undefined),
    refreshCalibration: vi.fn().mockResolvedValue(undefined),
    refreshAlignment: vi.fn().mockResolvedValue(undefined),
    selectCamera: vi.fn().mockResolvedValue(undefined),
    setNetworkCameraUrl: vi.fn().mockResolvedValue(true),
    captureFrame: vi.fn().mockResolvedValue(undefined),
  };
  useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id });
  useCameraStore.setState({
    devices,
    selectedCameraId,
    overlayState: null,
    calibration: null,
    alignment: null,
    loading: false,
    captureStage: 'idle',
    error: null,
    ...actions,
  });
  return actions;
}

const webcam = {
  camera_id: 'cam-1', display_name: 'Desk webcam', backend_kind: 'mock_snapshot' as const,
  available: true, width_px: 1920, height_px: 1080, status_text: 'Ready',
};

describe('CameraContent', () => {
  it('keeps XRF cable help visible until a listed camera is selected', async () => {
    const actions = setUp([]);
    const profile = useMachineStore.getState().profiles[0];
    useMachineStore.setState({ profiles: [{ ...profile, preset_id: 'onelaser_xrf' }] });
    render(<CameraContent />);
    await waitFor(() => expect(actions.refreshAlignment).toHaveBeenCalled());
    expect(screen.getByText(/separate USB cable/)).toBeDefined();
    act(() => useCameraStore.setState({ devices: [webcam] }));
    expect(screen.getByText(/separate USB cable/)).toBeDefined();
    act(() => useCameraStore.setState({ selectedCameraId: webcam.camera_id }));
    expect(screen.queryByText(/separate USB cable/)).toBeNull();
    act(() => useCameraStore.setState({ devices: [] }));
    expect(screen.getByText(/separate USB cable/)).toBeDefined();
    expect(actions.selectCamera).not.toHaveBeenCalled();
  });

  it('shows the no-camera empty state with a working Rescan button', async () => {
    const actions = setUp([]);
    render(<CameraContent />);
    await waitFor(() => expect(actions.refreshAlignment).toHaveBeenCalled());

    expect(screen.getByText('No cameras found')).toBeDefined();
    expect(screen.getByText('Plug one in, then rescan.')).toBeDefined();
    const rescan = screen.getAllByRole('button', { name: 'Rescan Cameras' });
    expect(rescan).toHaveLength(1);
    const before = actions.refreshDevices.mock.calls.length;
    fireEvent.click(rescan[0]);
    expect(actions.refreshDevices).toHaveBeenCalledTimes(before + 1);
    // Capture is still there, disabled without a camera.
    expect((screen.getByRole('button', { name: 'Capture New Image' }) as HTMLButtonElement).disabled).toBe(true);
  });

  it('shows the status line, Rescan and Capture once a camera is found', async () => {
    const actions = setUp([webcam], 'cam-1');
    render(<CameraContent />);
    await waitFor(() => expect(actions.refreshAlignment).toHaveBeenCalled());

    expect(screen.queryByText('Plug one in, then rescan.')).toBeNull();
    expect(screen.getByText('Ready')).toBeDefined();
    expect(screen.getByRole('button', { name: 'Rescan Cameras' })).toBeDefined();
    const capture = screen.getByRole('button', { name: 'Capture New Image' }) as HTMLButtonElement;
    expect(capture.disabled).toBe(false);
    fireEvent.click(capture);
    expect(actions.captureFrame).toHaveBeenCalledTimes(1);
  });

  it('groups the camera tools without empty diagnostics or idle setup instructions', async () => {
    const actions = setUp([{ ...webcam, backend_kind: 'native' }], 'cam-1');
    render(<CameraContent />);
    await waitFor(() => expect(actions.refreshAlignment).toHaveBeenCalled());
    for (const name of ['Start live view', 'Rescan Cameras', 'Capture New Image']) {
      const button = screen.getByRole('button', { name });
      expect(button.textContent).toBe('');
      expect(button.querySelector('svg')).not.toBeNull();
    }
    expect(screen.queryByText(/No frame|: none|Capture an image before/)).toBeNull();
  });

  it('picks the camera with the shared dropdown', async () => {
    const actions = setUp([webcam]);
    render(<CameraContent />);
    await waitFor(() => expect(actions.refreshAlignment).toHaveBeenCalled());

    expect(screen.getByText('Cameras available: 1')).toBeDefined();
    expect(selectedOptionLabel('Device')).toBe('Choose camera');
    await chooseOptionByValue('Device', 'cam-1');
    expect(actions.selectCamera).toHaveBeenCalledWith('cam-1');
  });

  it('shows friendly disconnected label, status, and disabled Capture when saved camera is offline', async () => {
    const actions = setUp([], 'camera-native:uvc-0c45-636d');
    const profile = makeMachineProfile({
      selected_camera_id: 'camera-native:uvc-0c45-636d',
      selected_camera_name: 'LP-OCM-G160U2C-J',
    });
    useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id });
    useCameraStore.setState({
      alignment: {
        transform: { scale: 0.5, rotation_deg: 0, translation_x: 0, translation_y: 0 },
        rmse_mm: 0.1,
        quality_score: 0.98,
        solved_at: '2026-12-19T10:00:00Z',
        source: 'solved_points',
      },
    });
    render(<CameraContent />);
    await waitFor(() => expect(actions.refreshAlignment).toHaveBeenCalled());

    expect(selectedOptionLabel('Device')).toBe('LP-OCM-G160U2C-J (Disconnected)');
    expect(screen.queryByText(/camera-native:/)).toBeNull();
    expect(
      screen.getByText('Saved camera is not connected. Reconnect it and click Rescan — your alignment is preserved.'),
    ).toBeDefined();
    expect((screen.getByRole('button', { name: 'Capture New Image' }) as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByRole('button', { name: 'Rescan Cameras' }) as HTMLButtonElement).disabled).toBe(false);
    expect((screen.getByRole('combobox', { name: /Device/ }) as HTMLButtonElement).disabled).toBe(false);
    expect(screen.getByText('Alignment: 98%')).toBeDefined();
  });

  it('falls back to "Saved camera (Disconnected)" when no camera display name is saved', async () => {
    const actions = setUp([], 'camera-native:uvc-0c45-636d');
    render(<CameraContent />);
    await waitFor(() => expect(actions.refreshAlignment).toHaveBeenCalled());

    expect(selectedOptionLabel('Device')).toBe('Saved camera (Disconnected)');
    expect(screen.queryByText(/camera-native:/)).toBeNull();
  });

  it('replaces the latest capture slot with live view and restores it on stop', async () => {
    const play = vi.spyOn(HTMLMediaElement.prototype, 'play').mockResolvedValue();
    try {
      const actions = setUp([{ ...webcam, backend_kind: 'native' }], 'cam-1');
      useCameraStore.setState({
        overlayState: {
          selected_camera_id: 'cam-1',
          overlay_ready: true,
          frame: {
            handle_id: 'frame-1',
            camera_id: 'cam-1',
            file_path: '/tmp/frame.png',
            width_px: 1920,
            height_px: 1080,
            captured_at: '2026-12-20T23:00:00Z',
          },
          calibration: null,
          alignment: null,
        } as never,
      });
      const { container } = render(<CameraContent />);
      await waitFor(() => expect(actions.refreshAlignment).toHaveBeenCalled());

      const preview = () => container.querySelector('[data-camera-region="preview"]');
      expect(screen.getByAltText('Latest camera capture')).toBeDefined();
      expect(preview()?.querySelector('img')).not.toBeNull();
      expect(preview()?.querySelector('video')).toBeNull();

      fireEvent.click(screen.getByRole('button', { name: 'Start live view' }));
      await waitFor(() => expect(play).toHaveBeenCalledTimes(1));
      expect(screen.getByRole('button', { name: 'Stop live view' })).toBeDefined();
      expect(screen.getByLabelText('Desk webcam').tagName).toBe('VIDEO');

      // Live view occupies the preview slot instead of rendering alongside the still.
      expect(preview()?.querySelector('video')).not.toBeNull();
      expect(screen.queryByAltText('Latest camera capture')).toBeNull();
      expect(container.querySelector('[data-camera-region="status"] video')).toBeNull();

      fireEvent.click(screen.getByRole('button', { name: 'Stop live view' }));
      await waitFor(() => expect(screen.getByAltText('Latest camera capture')).toBeDefined());
      expect(preview()?.querySelector('video')).toBeNull();
    } finally {
      play.mockRestore();
    }
  });

  it('ends live view on a profile change without opening the shared camera again', async () => {
    const play = vi.spyOn(HTMLMediaElement.prototype, 'play').mockResolvedValue();
    const monitor = vi.mocked(openBrowserCameraMonitor);
    monitor.mockClear();
    try {
      const actions = setUp([{ ...webcam, backend_kind: 'native' }], 'cam-1');
      render(<CameraContent />);
      await waitFor(() => expect(actions.refreshAlignment).toHaveBeenCalled());
      fireEvent.click(screen.getByRole('button', { name: 'Start live view' }));
      await waitFor(() => expect(play).toHaveBeenCalledOnce());
      const other = makeMachineProfile({ id: 'other', selected_camera_id: 'cam-1' });
      act(() => useMachineStore.setState({ activeProfileId: other.id, profiles: [other] }));
      expect(screen.getByRole('button', { name: 'Start live view' })).toBeDefined();
      expect(monitor.mock.calls[0][2].signal.aborted).toBe(true);
      expect(monitor).toHaveBeenCalledOnce();
      fireEvent.click(screen.getByRole('button', { name: 'Start live view' }));
      await waitFor(() => expect(play).toHaveBeenCalledTimes(2));
    } finally {
      play.mockRestore();
    }
  });

  it('keeps the latest capture visible when live view fails to open', async () => {
    vi.mocked(openBrowserCameraMonitor).mockRejectedValueOnce(new Error('Camera busy'));
    const actions = setUp([{ ...webcam, backend_kind: 'native' }], 'cam-1');
    useCameraStore.setState({
      overlayState: {
        selected_camera_id: 'cam-1',
        overlay_ready: true,
        frame: {
          handle_id: 'frame-1',
          camera_id: 'cam-1',
          file_path: '/tmp/frame.png',
          width_px: 1920,
          height_px: 1080,
          captured_at: '2026-12-20T23:00:00Z',
        },
        calibration: null,
        alignment: null,
      } as never,
    });
    render(<CameraContent />);
    await waitFor(() => expect(actions.refreshAlignment).toHaveBeenCalled());

    fireEvent.click(screen.getByRole('button', { name: 'Start live view' }));
    await waitFor(() => expect(screen.getByRole('alert').textContent).toBe('Camera busy'));
    expect(screen.getByAltText('Latest camera capture')).toBeDefined();
  });

  it('allows entering, testing, using, and removing a network camera URL', async () => {
    const testSpy = vi.spyOn(cameraService, 'testNetworkCameraUrl').mockResolvedValue({
      width_px: 1280,
      height_px: 720,
      media_type: 'image/jpeg',
    });
    try {
      const actions = setUp([]);
      const profile = makeMachineProfile({ network_camera_url: 'http://192.168.1.50/stream' });
      useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id });
      render(<CameraContent />);
      await waitFor(() => expect(actions.refreshAlignment).toHaveBeenCalled());

      fireEvent.click(screen.getByRole('button', { name: 'Network camera' }));
      const urlInput = screen.getByLabelText('Camera URL') as HTMLInputElement;
      expect(urlInput.value).toBe('http://192.168.1.50/stream');

      fireEvent.change(urlInput, { target: { value: 'http://192.168.1.60:8080/mjpg' } });
      fireEvent.click(screen.getByRole('button', { name: 'Test connection' }));
      await waitFor(() => expect(screen.getByRole('status').textContent).toBe('Connected (1280×720)'));
      expect(testSpy).toHaveBeenCalledWith('http://192.168.1.60:8080/mjpg');

      fireEvent.click(screen.getByRole('button', { name: 'Use camera' }));
      await waitFor(() => expect(actions.setNetworkCameraUrl).toHaveBeenCalledWith('http://192.168.1.60:8080/mjpg'));

      fireEvent.click(screen.getByRole('button', { name: 'Network camera' }));
      fireEvent.click(screen.getByRole('button', { name: 'Remove camera' }));
      await waitFor(() => expect(actions.setNetworkCameraUrl).toHaveBeenCalledWith(null));
    } finally {
      testSpy.mockRestore();
    }
  });

  it('enables capture without browser live view for a network_http camera', async () => {
    const netCam = {
      camera_id: 'camera-net:http-192-168-1-50-stream',
      display_name: 'Network Camera (192.168.1.50)',
      backend_kind: 'network_http' as const,
      available: true,
      width_px: 0,
      height_px: 0,
      status_text: 'Ready',
    };
    const actions = setUp([netCam], netCam.camera_id);
    render(<CameraContent />);
    await waitFor(() => expect(actions.refreshAlignment).toHaveBeenCalled());

    expect(screen.queryByRole('button', { name: 'Start live view' })).toBeNull();
    const capture = screen.getByRole('button', { name: 'Capture New Image' }) as HTMLButtonElement;
    expect(capture.disabled).toBe(false);
    fireEvent.click(capture);
    expect(actions.captureFrame).toHaveBeenCalledTimes(1);
  });
});
