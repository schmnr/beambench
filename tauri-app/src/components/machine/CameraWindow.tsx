import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import { X } from '../../icons';
import { useUiStore } from '../../stores/uiStore';
import { CameraWorkspace } from './CameraContent';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { DIALOG_TONE, DialogButton, DialogFooter } from '../shared/DialogPrimitives';
import { IconButton } from '../shared/IconButton';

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
      headerActions={(
        <IconButton size="header" icon={<X size={14} />} label={t('common.close')} onClick={toggleCameraWindow} />
      )}
      footer={(
        <DialogFooter>
          <DialogButton tone={DIALOG_TONE.secondary} onClick={toggleCameraWindow}>
            {t('common.close')}
          </DialogButton>
        </DialogFooter>
      )}
    >
      <CameraWorkspace />
    </MovableResizableDialogFrame>,
    document.body,
  );
}
