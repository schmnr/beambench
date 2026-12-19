import { useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import {
  cancelQueuedBslWorkLight,
  clampWorkLightBrightness,
  clearBslWorkLightConnection,
  enqueueBslWorkLight,
  loadBslWorkLightState,
  nearestWorkLightLevel,
  resetBslWorkLightSync,
  saveBslWorkLightState,
  syncBslWorkLightOnConnect,
  targetBslWorkLightLevel,
  type StoredWorkLight,
} from '../../services/bslWorkLight';
import { machineService } from '../../services/machineService';
import { rangeTrackBackground } from '../shared/RangeInput';
import { ToggleSwitch } from '../shared/ToggleSwitch';

export { nearestWorkLightLevel, resetBslWorkLightSync };

export interface BslWorkLightProps {
  profileId?: string;
  adjustable?: boolean;
  syncOnConnect?: boolean;
  connected: boolean;
  ready: boolean;
}

/**
 * Switch and brightness slider for the laser's own camera work light.
 * Saves the last state and shares connect-sync tracking with the app-level
 * connection hook so the switch matches the physical LED without requiring
 * the board to report it.
 */
export function BslWorkLight({
  profileId,
  adjustable = false,
  syncOnConnect = false,
  connected,
  ready,
}: BslWorkLightProps) {
  const { t } = useTranslation();
  const [usb, setUsb] = useState(false);
  const [saved, setSaved] = useState<StoredWorkLight>(() => loadBslWorkLightState(profileId));
  const [error, setError] = useState('');

  const mountedRef = useRef(true);
  const readyRef = useRef(ready);
  const connectedRef = useRef(connected);
  const profileIdRef = useRef(profileId);
  const savedRef = useRef(saved);

  readyRef.current = ready;
  connectedRef.current = connected;
  profileIdRef.current = profileId;
  savedRef.current = saved;

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  useEffect(() => {
    let current = true;
    // Both checks read this computer only. Nothing is sent to the board.
    void Promise.all([machineService.bslStatusAvailable(), machineService.bslWorkLightConfigured()]).then(
      ([status, configured]) => { if (current && configured && status) setUsb(true); },
      () => {},
    );
    return () => { current = false; };
  }, []);

  useEffect(() => {
    if (!connected) {
      clearBslWorkLightConnection(profileId);
    }
  }, [connected, profileId]);

  useEffect(() => {
    if (!ready) {
      cancelQueuedBslWorkLight();
    }
  }, [ready]);

  useEffect(() => {
    if (!usb || !connected || !ready || !syncOnConnect) return;
    syncBslWorkLightOnConnect({
      profileId,
      adjustable,
      canSend: () => mountedRef.current && connectedRef.current && readyRef.current,
      onError: (e) => {
        if (mountedRef.current) setError(localizeBackendMessage(backendErrorMessage(e)));
      },
    });
  }, [usb, connected, ready, syncOnConnect, profileId, adjustable]);

  function handleCommandError(e: unknown, confirmedOn?: boolean) {
    if (!mountedRef.current) return;
    setError(localizeBackendMessage(backendErrorMessage(e)));
    if (confirmedOn !== undefined) {
      const reverted: StoredWorkLight = { ...savedRef.current, on: confirmedOn };
      savedRef.current = reverted;
      setSaved(reverted);
      saveBslWorkLightState(reverted, profileIdRef.current);
    }
  }

  function toggle() {
    if (!ready || !connected) return;
    const previousOn = saved.on;
    const next: StoredWorkLight = { ...saved, on: !previousOn };
    savedRef.current = next;
    setSaved(next);
    setError('');
    saveBslWorkLightState(next, profileId);
    enqueueBslWorkLight({
      level: targetBslWorkLightLevel(next.on, next.brightness, adjustable),
      canSend: () => mountedRef.current && connectedRef.current && readyRef.current,
      rollbackOn: previousOn,
      onError: handleCommandError,
    });
  }

  function changeBrightness(rawValue: number) {
    if (!ready || !connected) return;
    const previousOn = saved.on;
    const brightness = clampWorkLightBrightness(rawValue);
    const next: StoredWorkLight = { on: true, brightness };
    savedRef.current = next;
    setSaved(next);
    setError('');
    saveBslWorkLightState(next, profileId);
    enqueueBslWorkLight({
      level: targetBslWorkLightLevel(true, brightness, adjustable),
      canSend: () => mountedRef.current && connectedRef.current && readyRef.current,
      rollbackOn: previousOn,
      onError: handleCommandError,
    });
  }

  if (!usb || !connected) return null;

  return (
    <div className="space-y-1.5" data-testid="bsl-work-light">
      <div className="flex items-center justify-between gap-2">
        <span className="font-medium text-bb-text">{t('dialog.device_settings.bsl_work_light')}</span>
        <ToggleSwitch
          role="switch"
          active={saved.on}
          disabled={!ready}
          onClick={toggle}
          aria-label={t('dialog.device_settings.bsl_work_light')}
          testId="bsl-work-light-switch"
        />
      </div>
      {adjustable && (
        <label
          className={`flex min-h-bb-control items-center gap-2 text-label text-bb-text-muted transition-opacity ${
            saved.on ? '' : 'opacity-60'
          }`}
        >
          <span className="shrink-0">{t('dialog.adjust_image.brightness')}</span>
          <input type="range"
            min={0}
            max={100}
            step={1}
            disabled={!ready}
            value={saved.brightness}
            aria-valuetext={`${saved.brightness}%`}
            onChange={(event) => changeBrightness(Number(event.currentTarget.value))}
            className="bb-range min-w-0 flex-1 disabled:cursor-not-allowed disabled:opacity-50"
            style={{ background: rangeTrackBackground(saved.brightness, 0, 100) }}
            data-testid="bsl-work-light-brightness"
          />
        </label>
      )}
      {error && <p role="alert" className="text-bb-warning-fg">{error}</p>}
    </div>
  );
}
