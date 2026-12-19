import { useCallback, useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import { machineService } from '../../services/machineService';
import { useMachineStore } from '../../stores/machineStore';
import { rangeTrackBackground } from '../shared/RangeInput';
import { ToggleSwitch } from '../shared/ToggleSwitch';

/** Observed G3 Ultra PWM presets. Never extrapolate outside these values. */
const HARDWARE_LEVELS = [8, 9, 10, 20, 21, 22, 23, 30, 40, 50, 60, 70, 80] as const;
const MIN_HARDWARE_LEVEL = HARDWARE_LEVELS[0];
const MAX_HARDWARE_LEVEL = HARDWARE_LEVELS[HARDWARE_LEVELS.length - 1];
/** Default slider position (0..100) mapping to the factory preset level 23. */
const DEFAULT_BRIGHTNESS = Math.round(((23 - MIN_HARDWARE_LEVEL) / (MAX_HARDWARE_LEVEL - MIN_HARDWARE_LEVEL)) * 100);
const STORAGE_KEY_PREFIX = 'bb-bsl-work-light';

type Level = 'on' | 'off' | `level${number}`;

interface StoredWorkLight {
  on: boolean;
  brightness: number;
}

interface PendingCommand {
  level: Level;
  rollbackOn?: boolean;
}

/** Connections already synced to the saved light state since last disconnect. */
const syncedConnections = new Set<string>();
let disconnectListenerAttached = false;

function ensureDisconnectListener(): void {
  if (disconnectListenerAttached || typeof useMachineStore?.subscribe !== 'function') return;
  disconnectListenerAttached = true;
  useMachineStore.subscribe((state, previous) => {
    if (state.sessionState === 'disconnected' && previous.sessionState !== 'disconnected') {
      syncedConnections.clear();
    }
  });
}

/** Reset connect-sync tracking between tests. */
export function resetBslWorkLightSync(): void {
  syncedConnections.clear();
}

function clampBrightness(value: number): number {
  return Number.isFinite(value) ? Math.max(0, Math.min(100, Math.round(value))) : DEFAULT_BRIGHTNESS;
}

/** Map a 0..100 slider position to the nearest observed hardware preset. */
export function nearestWorkLightLevel(slider: number): (typeof HARDWARE_LEVELS)[number] {
  const clamped = clampBrightness(slider);
  const target = MIN_HARDWARE_LEVEL + (clamped / 100) * (MAX_HARDWARE_LEVEL - MIN_HARDWARE_LEVEL);
  let best: (typeof HARDWARE_LEVELS)[number] = HARDWARE_LEVELS[0];
  let bestDistance = Math.abs(best - target);
  for (let i = 1; i < HARDWARE_LEVELS.length; i += 1) {
    const candidate = HARDWARE_LEVELS[i];
    const distance = Math.abs(candidate - target);
    if (distance < bestDistance) {
      best = candidate;
      bestDistance = distance;
    }
  }
  return best;
}

function targetLevelFor(on: boolean, brightness: number, adjustable: boolean): Level {
  if (!on) return 'off';
  return adjustable ? `level${nearestWorkLightLevel(brightness)}` : 'on';
}

function storageKey(profileId?: string): string {
  return profileId ? `${STORAGE_KEY_PREFIX}:${profileId}` : STORAGE_KEY_PREFIX;
}

function loadWorkLightState(profileId?: string): StoredWorkLight {
  try {
    const raw = window.localStorage.getItem(storageKey(profileId));
    if (!raw) return { on: false, brightness: DEFAULT_BRIGHTNESS };
    const parsed = JSON.parse(raw) as Partial<StoredWorkLight> | null;
    if (!parsed || typeof parsed !== 'object') return { on: false, brightness: DEFAULT_BRIGHTNESS };
    return {
      on: typeof parsed.on === 'boolean' ? parsed.on : false,
      brightness: typeof parsed.brightness === 'number' ? clampBrightness(parsed.brightness) : DEFAULT_BRIGHTNESS,
    };
  } catch {
    return { on: false, brightness: DEFAULT_BRIGHTNESS };
  }
}

function saveWorkLightState(state: StoredWorkLight, profileId?: string): void {
  try {
    window.localStorage.setItem(storageKey(profileId), JSON.stringify(state));
  } catch {
    // Storage can be disabled; the setting still holds for this session.
  }
}

export interface BslWorkLightProps {
  profileId?: string;
  adjustable?: boolean;
  syncOnConnect?: boolean;
  connected: boolean;
  ready: boolean;
}

/**
 * Switch and brightness slider for the laser's own camera work light.
 * Saves the last state and syncs known G3 controllers on connect so the
 * switch matches the physical LED without requiring the board to report it.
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
  const [saved, setSaved] = useState<StoredWorkLight>(() => loadWorkLightState(profileId));
  const [error, setError] = useState('');

  const mountedRef = useRef(true);
  const readyRef = useRef(ready);
  const connectedRef = useRef(connected);
  const profileIdRef = useRef(profileId);
  const inFlightRef = useRef(false);
  const queuedRef = useRef<PendingCommand | null>(null);
  const lastConfirmedRef = useRef<Level | null>(null);
  const savedRef = useRef(saved);

  readyRef.current = ready;
  connectedRef.current = connected;
  profileIdRef.current = profileId;
  savedRef.current = saved;

  const syncKey = profileId ?? '';

  useEffect(() => {
    ensureDisconnectListener();
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      queuedRef.current = null;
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
      syncedConnections.delete(syncKey);
      lastConfirmedRef.current = null;
      queuedRef.current = null;
    }
  }, [connected, syncKey]);

  useEffect(() => {
    if (!ready) {
      queuedRef.current = null;
    }
  }, [ready]);

  const drainQueue = useCallback(async () => {
    inFlightRef.current = true;
    try {
      while (queuedRef.current !== null && mountedRef.current && connectedRef.current && readyRef.current) {
        const command = queuedRef.current;
        queuedRef.current = null;
        if (command.level === lastConfirmedRef.current) continue;
        if (mountedRef.current) setError('');
        try {
          await machineService.setBslWorkLight(command.level);
          lastConfirmedRef.current = command.level;
        } catch (e) {
          if (mountedRef.current) {
            setError(localizeBackendMessage(backendErrorMessage(e)));
            const confirmedOn = lastConfirmedRef.current !== null
              ? lastConfirmedRef.current !== 'off'
              : command.rollbackOn;
            if (confirmedOn !== undefined) {
              const reverted: StoredWorkLight = { ...savedRef.current, on: confirmedOn };
              savedRef.current = reverted;
              setSaved(reverted);
              saveWorkLightState(reverted, profileIdRef.current);
            }
          }
          queuedRef.current = null;
          break;
        }
      }
    } finally {
      inFlightRef.current = false;
      if (queuedRef.current !== null && mountedRef.current && connectedRef.current && readyRef.current) {
        void drainQueue();
      }
    }
  }, []);

  const enqueue = useCallback((command: PendingCommand) => {
    if (!connectedRef.current || !readyRef.current) return;
    if (!inFlightRef.current && lastConfirmedRef.current === command.level) return;
    queuedRef.current = command;
    if (!inFlightRef.current) {
      void drainQueue();
    }
  }, [drainQueue]);

  useEffect(() => {
    if (!usb || !connected || !ready || !syncOnConnect) return;
    if (syncedConnections.has(syncKey)) return;
    syncedConnections.add(syncKey);
    enqueue({ level: targetLevelFor(savedRef.current.on, savedRef.current.brightness, adjustable) });
  }, [usb, connected, ready, syncOnConnect, syncKey, adjustable, enqueue]);

  function toggle() {
    if (!ready || !connected) return;
    const previousOn = saved.on;
    const next: StoredWorkLight = { ...saved, on: !previousOn };
    savedRef.current = next;
    setSaved(next);
    saveWorkLightState(next, profileId);
    enqueue({
      level: targetLevelFor(next.on, next.brightness, adjustable),
      rollbackOn: previousOn,
    });
  }

  function changeBrightness(rawValue: number) {
    if (!ready || !connected) return;
    const previousOn = saved.on;
    const brightness = clampBrightness(rawValue);
    const next: StoredWorkLight = { on: true, brightness };
    savedRef.current = next;
    setSaved(next);
    saveWorkLightState(next, profileId);
    enqueue({
      level: targetLevelFor(true, brightness, adjustable),
      rollbackOn: previousOn,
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
