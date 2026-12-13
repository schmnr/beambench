import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { CameraContent } from '../CameraContent';
import { useCameraStore } from '../../../stores/cameraStore';
import { useMachineStore } from '../../../stores/machineStore';
import { makeMachineProfile } from '../../../test-utils/projectFixtures';
import { chooseOptionByValue, selectedOptionLabel } from '../../../test-utils/selectHelpers';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null) }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));
vi.mock('../../../services/cameraFrameAsset', () => ({
  cameraFrameAssetUrl: (path: string) => `asset://${path}`,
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

  it('picks the camera with the shared dropdown', async () => {
    const actions = setUp([webcam]);
    render(<CameraContent />);
    await waitFor(() => expect(actions.refreshAlignment).toHaveBeenCalled());

    expect(screen.getByText('Cameras available: 1')).toBeDefined();
    expect(selectedOptionLabel('Device')).toBe('Choose camera');
    await chooseOptionByValue('Device', 'cam-1');
    expect(actions.selectCamera).toHaveBeenCalledWith('cam-1');
  });
});
