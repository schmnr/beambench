import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import { useUiStore } from '../../stores/uiStore';
import { CameraWorkspace } from './CameraContent';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';

/** About the size of the old window (at least 420 wide, at most 70% of the screen tall). */
const INITIAL_WIDTH = 460;
const INITIAL_HEIGHT = 620;
const MIN_WIDTH = 420;
const MIN_HEIGHT = 320;

export function CameraWindow() {
  const { t } = useTranslation();
  const toggleCameraWindow = useUiStore((s) => s.toggleCameraWindow);

  return createPortal(
    <MovableResizableDialogFrame
      title={t('panels.machine.camera.title')}
      titleId="camera-window-title"
      testId="camera-window"
      initialWidth={INITIAL_WIDTH}
      initialHeight={INITIAL_HEIGHT}
      minWidth={MIN_WIDTH}
      minHeight={MIN_HEIGHT}
      onRequestClose={toggleCameraWindow}
      closeOnBackdropClick
      closeOnEscape={false}
    >
      <CameraWorkspace />
    </MovableResizableDialogFrame>,
    document.body,
  );
}
