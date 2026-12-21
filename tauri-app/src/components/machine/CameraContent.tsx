import { useState, useEffect } from 'react';
import { useTranslation } from 'react-i18next';
import { useCameraLiveView } from './CameraLiveView';
import { useCameraStore } from '../../stores/cameraStore';
import { useMachineStore } from '../../stores/machineStore';
import { useProjectStore } from '../../stores/projectStore';
import { CameraAlignmentDialog } from '../dialogs/CameraAlignmentDialog';
import {
  CameraCaptureActions,
  CameraOverlayControls,
  CameraOverlaySetupControls,
  CameraOverlayStatus,
  CameraStillPreview,
  RescanCamerasButton,
} from './CameraOverlayControls';
import { usePanelHost } from '../../panels';
import { EmptyState } from '../shared/EmptyState';
import { Select } from '../shared/Select';
import { CameraOff } from '../../icons';

/**
 * Camera panel content — extracted from CameraWindow for use inside
 * the panel system. No portal, no modal overlay, no close button
 * (panel chrome handles those).
 */
export function CameraContent() {
  const { orientation } = usePanelHost();
  return <CameraWorkspace wide={orientation === 'wide'} />;
}

/** Keep the dock and the floating camera window on the same controls and state. */
export function CameraWorkspace({ wide = false }: { wide?: boolean }) {
  const { t } = useTranslation();
  const profiles = useMachineStore((s) => s.profiles) ?? [];
  const activeProfileId = useMachineStore((s) => s.activeProfileId);
  const project = useProjectStore((s) => s.project);
  const devices = useCameraStore((s) => s.devices) ?? [];
  const selectedCameraId = useCameraStore((s) => s.selectedCameraId);
  const overlayState = useCameraStore((s) => s.overlayState);
  const loading = useCameraStore((s) => s.loading || !!s.focusRun);
  const refreshDevices = useCameraStore((s) => s.refreshDevices);
  const selectCamera = useCameraStore((s) => s.selectCamera);
  const refreshOverlayState = useCameraStore((s) => s.refreshOverlayState);
  const captureFrame = useCameraStore((s) => s.captureFrame);
  const refreshCalibration = useCameraStore((s) => s.refreshCalibration);
  const refreshAlignment = useCameraStore((s) => s.refreshAlignment);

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
  const offlineCameraName = activeProfile?.selected_camera_name?.trim()
    || (selectedCameraId ? activeProfile?.camera_configs?.[selectedCameraId]?.display_name?.trim() : undefined)
    || t('panels.machine.camera.saved_camera_fallback');
  const statusOverride = isSelectedCameraOffline
    ? t('panels.machine.camera.status.camera_disconnected')
    : selectedDevice?.status_text;
  const noCamerasFound = !selectedCameraId && devices.length === 0;
  const cameraStatusText = statusOverride ?? (!selectedDevice && devices.length > 0
    ? t('panels.machine.camera.status.cameras_available', { count: devices.length })
    : null);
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
  const liveDevice = hasActiveProfile && selectedDevice?.available && selectedDevice.backend_kind === 'native'
    ? selectedDevice
    : null;
  const live = useCameraLiveView(liveDevice, devices, activeProfileId ?? '');

  return (
    <div className={wide ? 'bb-bottom-camera text-label' : 'space-y-3 overflow-y-auto p-3 text-label'}>
      <section className="space-y-2" data-camera-region="status">
        {noCamerasFound && (
          <EmptyState
            icon={<CameraOff size={24} />}
            title={t('panels.machine.camera.status.no_cameras_found')}
            hint={t('panels.camera.no_camera_hint')}
            action={<RescanCamerasButton onRescan={rescan} />}
          />
        )}
        <CameraCaptureActions
          controlsEnabled={captureEnabled}
          onRescan={rescan}
          onCapture={capture}
          showRescan={!noCamerasFound}
          selector={
            <Select
              label={t('panels.machine.camera.device')}
              hideLabel
              selectClassName="w-full min-w-0"
              value={selectedCameraId ?? ''}
              options={deviceOptions}
              onChange={(value) => void selectCamera(value || null)}
              disabled={!hasActiveProfile || loading}
            />
          }
          liveView={live.button}
        />
        {live.error && <p role="alert" className="text-hint text-bb-warning-fg">{live.error}</p>}
        {!hasActiveProfile ? (
          <div className="text-hint text-bb-text-muted">{t('panels.machine.camera.select_profile_for_camera')}</div>
        ) : (
          <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1 text-hint text-bb-text-soft">
            {!noCamerasFound && cameraStatusText && (
              <span className="flex min-w-0 items-center gap-1.5 [overflow-wrap:anywhere]">
                <span aria-hidden className={`h-1.5 w-1.5 shrink-0 rounded-full ${captureEnabled
                  ? 'bg-bb-state-ready' : selectedCameraId ? 'bg-bb-warning' : 'bg-bb-text-muted'}`} />
                {cameraStatusText}
              </span>
            )}
            <CameraOverlayStatus />
          </div>
        )}
      </section>
      {(wide || overlayState?.frame || live.watching) && (
        <section data-camera-region="preview">
          {live.watching ? live.preview : <CameraStillPreview frame={overlayState?.frame} />}
        </section>
      )}
      <section data-camera-region="controls" className={wide ? undefined : 'border-t border-bb-border pt-2'}>
        <CameraOverlayControls />
      </section>
      <section data-camera-region="actions" className={wide ? undefined : 'border-t border-bb-border pt-3'}>
        <CameraOverlaySetupControls controlsEnabled={cameraControlsEnabled && !loading}
          onAlign={() => setShowAlignmentDialog(true)} />
      </section>

      {showAlignmentDialog && selectedCameraId && (
        <CameraAlignmentDialog onClose={() => setShowAlignmentDialog(false)} />
      )}
    </div>
  );
}
