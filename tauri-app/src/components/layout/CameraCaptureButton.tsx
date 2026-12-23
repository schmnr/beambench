import { useTranslation } from 'react-i18next';
import { APP_COMMANDS } from '../../commands/appCommandIds';
import { runCameraCapture, useCameraCaptureState } from '../../commands/cameraCapture';
import { RefreshCw } from '../../icons';
import { useCameraStore } from '../../stores/cameraStore';
import { IconButton } from '../shared/IconButton';

/** Takes a new camera picture from the top bar, so it works while designing too. */
export function CameraCaptureButton({ iconSize }: { iconSize: number }) {
  const { t } = useTranslation();
  const state = useCameraCaptureState();
  const stage = useCameraStore((s) => s.captureStage);
  const label = {
    remote: () => t('remote_host.remote_controls'),
    no_profile: () => t('panels.machine.camera.select_profile_for_camera'),
    no_camera: () => t('panels.machine.camera.choose_camera'),
    focusing: () => t('panels.machine.camera.capture_focusing'),
    // A capture asked for by another program reports no stages.
    capturing: () => t(`panels.machine.camera.capture_stage.${
      stage === 'idle' || stage === 'success' || stage === 'error' ? 'capturing' : stage}`),
    ready: () => t('panels.machine.camera.capture_new_image'),
  }[state]();

  return (
    <IconButton
      size="xs"
      testId="toolbar-camera-capture"
      commandId={state === 'ready' ? APP_COMMANDS.VIEW_CAPTURE_CAMERA : undefined}
      icon={<RefreshCw size={iconSize} />}
      label={label}
      busy={state === 'capturing'}
      disabled={state === 'remote' || state === 'no_profile' || state === 'focusing'}
      onClick={runCameraCapture}
    />
  );
}
