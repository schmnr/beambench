import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { CameraOverlayControls } from '../CameraOverlayControls';
import { useMachineStore } from '../../../stores/machineStore';
import { CameraWindow } from '../CameraWindow';
import { useCameraStore } from '../../../stores/cameraStore';
import { useUiStore } from '../../../stores/uiStore';
import { makeMachineProfile } from '../../../test-utils/projectFixtures';
import { selectedOptionLabel } from '../../../test-utils/selectHelpers';

const initialCameraState = useCameraStore.getState();
const initialMachineState = useMachineStore.getState();
const initialUiState = useUiStore.getState();

afterEach(() => {
  cleanup();
  useMachineStore.setState(initialMachineState, true);
  useCameraStore.setState(initialCameraState, true);
  useUiStore.setState(initialUiState, true);
});

describe('CameraWindow', () => {
  it('hydrates overlay, calibration, and alignment on mount even from a cold store', async () => {
    const refreshDevices = vi.fn().mockResolvedValue(undefined);
    const refreshOverlayState = vi.fn().mockResolvedValue(undefined);
    const refreshCalibration = vi.fn().mockResolvedValue(undefined);
    const refreshAlignment = vi.fn().mockResolvedValue(undefined);

    useCameraStore.setState({
      devices: [],
      selectedCameraId: null,
      overlayState: null,
      calibration: null,
      alignment: null,
      loading: false,
      error: null,
      refreshDevices,
      selectCamera: vi.fn().mockResolvedValue(undefined),
      refreshOverlayState,
      refreshCalibration,
      refreshAlignment,
      captureFrame: vi.fn().mockResolvedValue(undefined),
      solveCalibration: vi.fn().mockResolvedValue(undefined),
      saveCalibration: vi.fn().mockResolvedValue(undefined),
      resetCalibration: vi.fn().mockResolvedValue(undefined),
      solveAlignment: vi.fn().mockResolvedValue(undefined),
      saveAlignment: vi.fn().mockResolvedValue(undefined),
      resetAlignment: vi.fn().mockResolvedValue(undefined),
    });
    useUiStore.setState({ toggleCameraWindow: vi.fn() });

    render(<CameraWindow />);

    await waitFor(() => {
      expect(refreshDevices).toHaveBeenCalled();
      expect(refreshOverlayState).toHaveBeenCalled();
      expect(refreshCalibration).toHaveBeenCalled();
      expect(refreshAlignment).toHaveBeenCalled();
    });
  });

  it('shows friendly disconnected camera option, disables Capture, and keeps alignment intact when offline', async () => {
    const profile = makeMachineProfile({
      selected_camera_id: 'camera-native:uvc-0c45-636d',
      selected_camera_name: 'LP-OCM-G160U2C-J',
    });
    const refreshAlignment = vi.fn().mockResolvedValue(undefined);
    useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id });
    useCameraStore.setState({
      devices: [],
      selectedCameraId: 'camera-native:uvc-0c45-636d',
      overlayState: null,
      calibration: null,
      alignment: {
        transform: { scale: 0.5, rotation_deg: 0, translation_x: 0, translation_y: 0 },
        rmse_mm: 0.1,
        quality_score: 0.96,
        solved_at: '2026-12-19T10:00:00Z',
        source: 'solved_points',
      },
      loading: false,
      error: null,
      refreshDevices: vi.fn().mockResolvedValue(undefined),
      selectCamera: vi.fn().mockResolvedValue(undefined),
      refreshOverlayState: vi.fn().mockResolvedValue(undefined),
      refreshCalibration: vi.fn().mockResolvedValue(undefined),
      refreshAlignment,
      captureFrame: vi.fn().mockResolvedValue(undefined),
    });
    useUiStore.setState({ toggleCameraWindow: vi.fn() });

    render(<CameraWindow />);

    await waitFor(() => expect(refreshAlignment).toHaveBeenCalled());
    expect(selectedOptionLabel('Device')).toBe('LP-OCM-G160U2C-J (Disconnected)');
    expect(screen.queryByText(/camera-native:/)).toBeNull();
    expect(
      screen.getByText('Saved camera is not connected. Reconnect it and click Rescan — your alignment is preserved.'),
    ).toBeDefined();
    expect((screen.getByRole('button', { name: 'Capture New Image' }) as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByRole('button', { name: 'Rescan Cameras' }) as HTMLButtonElement).disabled).toBe(false);
    expect((screen.getByRole('combobox', { name: /Device/ }) as HTMLButtonElement).disabled).toBe(false);
    expect(screen.getByText('Alignment: 96%')).toBeDefined();
  });
});

describe('CameraOverlayControls', () => {
  it('disables display controls without a profile and enables them for a disconnected profile', () => {
    const setOverlayVisible = vi.fn();
    const setOverlayOpacity = vi.fn();
    useMachineStore.setState({ activeProfileId: null, sessionState: 'disconnected' });
    useCameraStore.setState({ overlayVisible: true, setOverlayVisible, setOverlayOpacity });
    render(<CameraOverlayControls />);
    const visibility = screen.getByRole('checkbox');
    const opacity = screen.getByRole('slider', { name: /Opacity/ });
    expect(visibility).toHaveProperty('disabled', true);
    expect(visibility).toHaveProperty('checked', false);
    expect(opacity).toHaveProperty('disabled', true);
    (visibility as HTMLInputElement).click();
    expect(setOverlayVisible).not.toHaveBeenCalled();
    act(() => useMachineStore.setState({ activeProfileId: 'profile-1' }));
    expect(visibility).toHaveProperty('disabled', false);
    expect(opacity).toHaveProperty('disabled', false);
    fireEvent.click(visibility);
    fireEvent.change(opacity, { target: { value: '0.7' } });
    expect(setOverlayVisible).toHaveBeenCalledWith(false);
    expect(setOverlayOpacity).toHaveBeenCalledWith(0.7);
  });

  it('sets Exposure and Shadows, and a double click puts one back', () => {
    window.localStorage.clear();
    useMachineStore.setState({ activeProfileId: 'profile-1', sessionState: 'disconnected' });
    useCameraStore.setState({ overlayTone: { exposure: 0, shadows: 0 } });
    render(<CameraOverlayControls />);
    const exposure = screen.getByRole('slider', { name: /Exposure/ });
    const shadows = screen.getByRole('slider', { name: /Shadows/ });
    fireEvent.change(exposure, { target: { value: '0.5' } });
    fireEvent.change(shadows, { target: { value: '0.8' } });
    expect(useCameraStore.getState().overlayTone).toEqual({ exposure: 0.5, shadows: 0.8 });
    expect(JSON.parse(window.localStorage.getItem('bb-camera-tone') ?? 'null')).toEqual({ exposure: 0.5, shadows: 0.8 });
    fireEvent.doubleClick(exposure);
    expect(useCameraStore.getState().overlayTone).toEqual({ exposure: 0, shadows: 0.8 });
    act(() => useCameraStore.setState({ overlayTone: { exposure: 0, shadows: 0 } }));
  });
});
