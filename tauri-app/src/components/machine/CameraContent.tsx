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
import { Button } from '../shared/Button';
import { TextInput } from '../shared/TextInput';
import { ToolButton } from '../shared/ToolButton';
import { CameraOff, Link2 } from '../../icons';
import { cameraService } from '../../services/cameraService';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';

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
  const setNetworkCameraUrl = useCameraStore((s) => s.setNetworkCameraUrl);
  const refreshOverlayState = useCameraStore((s) => s.refreshOverlayState);
  const captureFrame = useCameraStore((s) => s.captureFrame);
  const refreshCalibration = useCameraStore((s) => s.refreshCalibration);
  const refreshAlignment = useCameraStore((s) => s.refreshAlignment);

  const [showAlignmentDialog, setShowAlignmentDialog] = useState(false);
  const [networkOpen, setNetworkOpen] = useState(false);
  const [networkUrlDraft, setNetworkUrlDraft] = useState('');
  const [networkBusy, setNetworkBusy] = useState(false);
  const [networkNotice, setNetworkNotice] = useState<{ tone: 'ok' | 'error'; text: string } | null>(null);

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
  const savedNetworkUrl = activeProfile?.network_camera_url ?? '';
  useEffect(() => {
    setNetworkUrlDraft(savedNetworkUrl);
    setNetworkNotice(null);
  }, [activeProfileId, savedNetworkUrl]);

  const handleTestNetworkUrl = async () => {
    const trimmed = networkUrlDraft.trim();
    if (!trimmed || networkBusy) return;
    setNetworkBusy(true);
    setNetworkNotice(null);
    try {
      const result = await cameraService.testNetworkCameraUrl(trimmed);
      setNetworkNotice({
        tone: 'ok',
        text: t('panels.machine.camera.network_test_ok', {
          width: result.width_px,
          height: result.height_px,
        }),
      });
    } catch (error) {
      setNetworkNotice({
        tone: 'error',
        text: localizeBackendMessage(backendErrorMessage(error)),
      });
    } finally {
      setNetworkBusy(false);
    }
  };

  const handleSaveNetworkUrl = async () => {
    const trimmed = networkUrlDraft.trim();
    if (!trimmed || networkBusy) return;
    setNetworkBusy(true);
    setNetworkNotice(null);
    try {
      const saved = await setNetworkCameraUrl(trimmed);
      if (saved) {
        setNetworkOpen(false);
      }
    } finally {
      setNetworkBusy(false);
    }
  };

  const handleRemoveNetworkUrl = async () => {
    if (networkBusy) return;
    setNetworkBusy(true);
    setNetworkNotice(null);
    try {
      const cleared = await setNetworkCameraUrl(null);
      if (cleared) {
        setNetworkUrlDraft('');
        setNetworkOpen(false);
      }
    } finally {
      setNetworkBusy(false);
    }
  };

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
  const showXrfHint = activeProfile?.preset_id === 'onelaser_xrf' && !selectedDevice;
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
            hint={showXrfHint
              ? t('panels.camera.xrf_usb_hint')
              : t('panels.camera.no_camera_hint')}
            action={<RescanCamerasButton onRescan={rescan} />}
          />
        )}
        {showXrfHint && !noCamerasFound && (
          <p className="text-hint text-bb-text-muted">{t('panels.camera.xrf_usb_hint')}</p>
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
          networkAction={
            <ToolButton
              label={t('panels.machine.camera.network_camera')}
              icon={<Link2 size={16} aria-hidden />}
              tone={networkOpen || Boolean(savedNetworkUrl) ? 'tint' : undefined}
              disabled={!hasActiveProfile || loading}
              onClick={() => {
                setNetworkNotice(null);
                setNetworkOpen((open) => !open);
              }}
            />
          }
          liveView={live.button}
        />
        {networkOpen && hasActiveProfile && (
          <div className="space-y-2 rounded-bb-control border border-bb-border bg-bb-surface-2/60 p-2">
            <TextInput
              stacked
              type="url"
              autoComplete="off"
              label={t('panels.machine.camera.network_url')}
              placeholder={t('panels.machine.camera.network_url_placeholder')}
              value={networkUrlDraft}
              onChange={(value) => {
                setNetworkUrlDraft(value);
                setNetworkNotice(null);
              }}
              onKeyDown={(event) => {
                if (event.key === 'Enter' && networkUrlDraft.trim() && !networkBusy) {
                  event.preventDefault();
                  void handleSaveNetworkUrl();
                }
              }}
              disabled={networkBusy}
            />
            <div className="flex flex-wrap items-center gap-1.5">
              <Button
                disabled={!networkUrlDraft.trim() || networkBusy}
                busy={networkBusy}
                onClick={() => void handleTestNetworkUrl()}
              >
                {t('panels.machine.camera.network_test')}
              </Button>
              <Button
                tone="primary"
                disabled={!networkUrlDraft.trim() || networkBusy}
                onClick={() => void handleSaveNetworkUrl()}
              >
                {t('panels.machine.camera.network_use')}
              </Button>
              {savedNetworkUrl && (
                <Button
                  tone="quiet"
                  disabled={networkBusy}
                  onClick={() => void handleRemoveNetworkUrl()}
                >
                  {t('panels.machine.camera.network_remove')}
                </Button>
              )}
            </div>
            {networkNotice && (
              <p
                role={networkNotice.tone === 'error' ? 'alert' : 'status'}
                className={networkNotice.tone === 'error' ? 'text-hint text-bb-warning-fg' : 'text-hint text-bb-text-soft'}
              >
                {networkNotice.text}
              </p>
            )}
          </div>
        )}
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
