import { useState, useEffect } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import { CameraLiveView } from './CameraLiveView';
import { CameraOff, X } from '../../icons';
import { useCameraStore } from '../../stores/cameraStore';
import { useMachineStore } from '../../stores/machineStore';
import { useProjectStore } from '../../stores/projectStore';
import { useUiStore } from '../../stores/uiStore';
import { CameraAlignmentDialog } from '../dialogs/CameraAlignmentDialog';
import {
  CameraCaptureActions,
  CameraOverlayControls,
  CameraOverlaySetupControls,
  CameraOverlayStatus,
  CameraStillPreview,
  RescanCamerasButton,
} from './CameraOverlayControls';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { DIALOG_TONE, DialogButton, DialogFooter } from '../shared/DialogPrimitives';
import { Button } from '../shared/Button';
import { IconButton } from '../shared/IconButton';
import { EmptyState } from '../shared/EmptyState';
import { Select } from '../shared/Select';

/** About the size of the old window (at least 420 wide, at most 70% of the screen tall). */
const INITIAL_WIDTH = 460;
const INITIAL_HEIGHT = 620;
const MIN_WIDTH = 420;
const MIN_HEIGHT = 320;

export function CameraWindow() {
  const { t } = useTranslation();
  const profiles = useMachineStore((s) => s.profiles) ?? [];
  const activeProfileId = useMachineStore((s) => s.activeProfileId);
  const project = useProjectStore((s) => s.project);
  const devices = useCameraStore((s) => s.devices) ?? [];
  const selectedCameraId = useCameraStore((s) => s.selectedCameraId);
  const overlayState = useCameraStore((s) => s.overlayState);
  const calibration = useCameraStore((s) => s.calibration);
  const alignment = useCameraStore((s) => s.alignment);
  const loading = useCameraStore((s) => s.loading);
  const refreshDevices = useCameraStore((s) => s.refreshDevices);
  const selectCamera = useCameraStore((s) => s.selectCamera);
  const refreshOverlayState = useCameraStore((s) => s.refreshOverlayState);
  const captureFrame = useCameraStore((s) => s.captureFrame);
  const refreshCalibration = useCameraStore((s) => s.refreshCalibration);
  const refreshAlignment = useCameraStore((s) => s.refreshAlignment);
  const resetCalibration = useCameraStore((s) => s.resetCalibration);
  const resetAlignment = useCameraStore((s) => s.resetAlignment);
  const toggleCameraWindow = useUiStore((s) => s.toggleCameraWindow);

  const [showAlignmentDialog, setShowAlignmentDialog] = useState(false);

  // Refresh devices, overlay state, calibration and alignment on mount
  useEffect(() => {
    void (async () => {
      await refreshDevices();
      await refreshOverlayState();
      await refreshCalibration();
      await refreshAlignment();
    })();
  }, []); // eslint-disable-line react-hooks/exhaustive-deps

  const activeProfile = profiles.find((profile) => profile.id === activeProfileId) ?? null;
  const selectedDevice = devices.find((device) => device.camera_id === selectedCameraId);
  const hasActiveProfile = activeProfileId !== null;
  const cameraControlsEnabled = hasActiveProfile && !!selectedCameraId;
  const isSelectedCameraOffline = Boolean(hasActiveProfile && selectedCameraId && !selectedDevice);
  const captureEnabled = cameraControlsEnabled && Boolean(selectedDevice?.available);
  const canAlignCamera = cameraControlsEnabled && Boolean(overlayState?.frame) && !loading;
  const offlineCameraName = activeProfile?.selected_camera_name?.trim()
    || (selectedCameraId ? activeProfile?.camera_configs?.[selectedCameraId]?.display_name?.trim() : undefined)
    || t('panels.machine.camera.saved_camera_fallback');
  const statusOverride = isSelectedCameraOffline
    ? t('panels.machine.camera.status.camera_disconnected')
    : (selectedDevice?.status_text ?? overlayState?.frame?.captured_at);
  // The case that reads "No cameras found": shown as an empty state with Rescan, as in the Camera panel.
  const noCamerasFound = statusOverride == null && devices.length === 0;
  const cameraStatusText = statusOverride
    ?? (devices.length > 0
      ? t('panels.machine.camera.status.cameras_available', { count: devices.length })
      : t('panels.machine.camera.status.no_cameras_found'));
  const emptyDeviceLabel = devices.length > 0
    ? t('panels.machine.camera.choose_camera')
    : t('panels.machine.camera.no_camera');
  const deviceOptions = [
    { value: '', label: emptyDeviceLabel },
    ...(selectedCameraId && !selectedDevice
      ? [{
          value: selectedCameraId,
          label: t('panels.machine.camera.disconnected_option', { name: offlineCameraName }),
        }]
      : []),
    ...devices.map((device) => ({ value: device.camera_id, label: device.display_name })),
  ];

  const rescan = () => void refreshDevices();
  const capture = () => void captureFrame(project?.workspace ?? null);

  // Escape never closed this window, so the frame keeps it that way. The
  // alignment dialog opens on top as its own dialog.
  return <>
    {createPortal(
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
      <div className="min-h-0 flex-1 space-y-3 overflow-y-auto px-[18px] py-3 text-label">
        {/* Header with status + actions */}
        {hasActiveProfile && selectedDevice?.available && selectedDevice.backend_kind === 'native' &&
          <CameraLiveView key={activeProfileId + ':' + selectedDevice.camera_id} device={selectedDevice} devices={devices} />}
        {noCamerasFound ? (
          <>
            <EmptyState
              icon={<CameraOff size={24} />}
              title={cameraStatusText}
              hint={t('panels.camera.no_camera_hint')}
              action={<RescanCamerasButton onRescan={rescan} />}
            />
            <CameraCaptureActions
              controlsEnabled={captureEnabled}
              onRescan={rescan}
              onCapture={capture}
              showRescan={false}
            />
          </>
        ) : (
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="text-bb-text-muted">
              {cameraStatusText}
            </div>
            <CameraCaptureActions
              controlsEnabled={captureEnabled}
              onRescan={rescan}
              onCapture={capture}
            />
          </div>
        )}

        {/* Device selector */}
        <Select
          label={t('panels.machine.camera.device')}
          value={selectedCameraId ?? ''}
          options={deviceOptions}
          onChange={(value) => void selectCamera(value || null)}
          disabled={!hasActiveProfile || loading}
        />

        {!hasActiveProfile && (
          <div className="text-hint text-bb-text-muted">
            {t('panels.machine.camera.select_profile_for_camera')}
          </div>
        )}

        {/* Status grid */}
        <CameraOverlayStatus />

        <CameraStillPreview frame={overlayState?.frame} />
        <CameraOverlayControls />
        <CameraOverlaySetupControls controlsEnabled={cameraControlsEnabled && !loading} />

        {/* Action buttons */}
        <div className="flex flex-wrap gap-1.5">
          {calibration && !alignment && (
            <Button
              fill
              disabled={!cameraControlsEnabled || loading}
              onClick={() => void resetCalibration()}
            >
              {t('panels.machine.camera.reset_calibration')}
            </Button>
          )}
          <Button
            fill
            disabled={!cameraControlsEnabled || !alignment || loading}
            onClick={() => void resetAlignment()}
          >
            {t('panels.machine.camera.reset_alignment')}
          </Button>
        </div>

        <details className="text-bb-text-soft">
          <summary className="cursor-pointer select-none font-medium hover:text-bb-text">
            {t('panels.machine.camera.advanced_actions')}
          </summary>
          <div className="mt-1.5">
            <Button
              disabled={!cameraControlsEnabled || loading}
              onClick={() => void refreshOverlayState()}
            >
              {t('panels.machine.camera.reload_camera_state')}
            </Button>
          </div>
        </details>

        <div className="flex flex-wrap gap-1.5">
          <Button
            tone="primary"
            disabled={!canAlignCamera}
            onClick={() => setShowAlignmentDialog(true)}
          >
            {t('panels.machine.camera.align_camera')}
          </Button>
        </div>
        {cameraControlsEnabled && !overlayState?.frame && (
          <div className="text-hint text-bb-text-muted">
            {t('panels.machine.camera.capture_before_alignment')}
          </div>
        )}
      </div>
    </MovableResizableDialogFrame>,
    document.body,
    )}
    {showAlignmentDialog && selectedCameraId && (
      <CameraAlignmentDialog onClose={() => setShowAlignmentDialog(false)} />
    )}
  </>;
}
