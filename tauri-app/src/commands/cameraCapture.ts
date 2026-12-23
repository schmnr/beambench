import { useCameraStore } from '../stores/cameraStore';
import { useMachineStore } from '../stores/machineStore';
import { useProjectStore } from '../stores/projectStore';
import { useRemoteHostStore } from '../stores/remoteHostStore';
import { useUiStore } from '../stores/uiStore';

/** What the camera capture button and its shortcut can do right now. */
export type CameraCaptureState = 'remote' | 'no_profile' | 'no_camera' | 'focusing' | 'capturing' | 'ready';

function captureState(
  remote: boolean,
  activeProfileId: string | null,
  camera: Pick<ReturnType<typeof useCameraStore.getState>, 'selectedCameraId' | 'focusRun' | 'loading'>,
): CameraCaptureState {
  if (remote) return 'remote';
  if (activeProfileId === null) return 'no_profile';
  if (camera.focusRun) return 'focusing';
  if (camera.loading) return 'capturing';
  return camera.selectedCameraId ? 'ready' : 'no_camera';
}

export function useCameraCaptureState(): CameraCaptureState {
  const remote = useRemoteHostStore((s) => s.enabled);
  const activeProfileId = useMachineStore((s) => s.activeProfileId);
  return useCameraStore((s) => captureState(remote, activeProfileId, s));
}

/** Take a new camera picture, or open the camera panel when no camera is chosen. */
export function runCameraCapture(): void {
  const camera = useCameraStore.getState();
  const state = captureState(
    useRemoteHostStore.getState().enabled,
    useMachineStore.getState().activeProfileId,
    camera,
  );
  if (state === 'ready') {
    void camera.captureFrame(useProjectStore.getState().project?.workspace ?? null);
  } else if (state === 'no_camera') {
    useUiStore.getState().showPanel('camera');
  }
}
