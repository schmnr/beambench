import { machineService } from './machineService';

/** Observed G3 Ultra PWM presets. Never extrapolate outside these values. */
const HARDWARE_LEVELS = [8, 9, 10, 20, 21, 22, 23, 30, 40, 50, 60, 70, 80] as const;
const MIN_HARDWARE_LEVEL = HARDWARE_LEVELS[0];
const MAX_HARDWARE_LEVEL = HARDWARE_LEVELS[HARDWARE_LEVELS.length - 1];
/** Default slider position (0..100) mapping to the factory preset level 23. */
export const DEFAULT_WORK_LIGHT_BRIGHTNESS = Math.round(
  ((23 - MIN_HARDWARE_LEVEL) / (MAX_HARDWARE_LEVEL - MIN_HARDWARE_LEVEL)) * 100,
);
const STORAGE_KEY_PREFIX = 'bb-bsl-work-light';

export type BslWorkLightLevel = 'on' | 'off' | `level${number}`;

export interface StoredWorkLight {
  on: boolean;
  brightness: number;
}

export interface WorkLightCommand {
  level: BslWorkLightLevel;
  canSend: () => boolean;
  rollbackOn?: boolean;
  onSuccess?: () => void;
  onSettled?: () => void;
  onError?: (error: unknown, confirmedOn?: boolean) => void;
}

interface QueuedEntry {
  command: WorkLightCommand;
  generation: number;
}

/** Connections already synced to the saved light state since last disconnect. */
const syncedConnections = new Set<string>();
/** Sync requests currently queued or in flight for the active connection. */
const inFlightSyncKeys = new Set<string>();
let connectionGeneration = 0;
let inFlight = false;
let queuedEntry: QueuedEntry | null = null;
let lastConfirmedLevel: BslWorkLightLevel | null = null;

export function clampWorkLightBrightness(value: number): number {
  return Number.isFinite(value)
    ? Math.max(0, Math.min(100, Math.round(value)))
    : DEFAULT_WORK_LIGHT_BRIGHTNESS;
}

/** Map a 0..100 slider position to the nearest observed hardware preset. */
export function nearestWorkLightLevel(slider: number): (typeof HARDWARE_LEVELS)[number] {
  const clamped = clampWorkLightBrightness(slider);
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

export function targetBslWorkLightLevel(
  on: boolean,
  brightness: number,
  adjustable: boolean,
): BslWorkLightLevel {
  if (!on) return 'off';
  return adjustable ? `level${nearestWorkLightLevel(brightness)}` : 'on';
}

function storageKey(profileId?: string): string {
  return profileId ? `${STORAGE_KEY_PREFIX}:${profileId}` : STORAGE_KEY_PREFIX;
}

export function loadBslWorkLightState(profileId?: string): StoredWorkLight {
  try {
    const raw = window.localStorage.getItem(storageKey(profileId));
    if (!raw) return { on: false, brightness: DEFAULT_WORK_LIGHT_BRIGHTNESS };
    const parsed = JSON.parse(raw) as Partial<StoredWorkLight> | null;
    if (!parsed || typeof parsed !== 'object') {
      return { on: false, brightness: DEFAULT_WORK_LIGHT_BRIGHTNESS };
    }
    return {
      on: typeof parsed.on === 'boolean' ? parsed.on : false,
      brightness: typeof parsed.brightness === 'number'
        ? clampWorkLightBrightness(parsed.brightness)
        : DEFAULT_WORK_LIGHT_BRIGHTNESS,
    };
  } catch {
    return { on: false, brightness: DEFAULT_WORK_LIGHT_BRIGHTNESS };
  }
}

export function saveBslWorkLightState(state: StoredWorkLight, profileId?: string): void {
  try {
    window.localStorage.setItem(storageKey(profileId), JSON.stringify(state));
    window.dispatchEvent(new Event('beambench:editor-choices'));
  } catch {
    // Storage can be disabled; the setting still holds for this session.
  }
}

function syncKeyFor(profileId?: string): string {
  return profileId ?? '';
}

function dropQueuedForGeneration(generation: number): void {
  if (queuedEntry !== null && queuedEntry.generation === generation) {
    const dropped = queuedEntry;
    queuedEntry = null;
    dropped.command.onSettled?.();
  }
}

async function drainQueue(): Promise<void> {
  inFlight = true;
  try {
    while (queuedEntry !== null) {
      const { command, generation } = queuedEntry;
      queuedEntry = null;
      if (generation !== connectionGeneration || !command.canSend()) {
        command.onSettled?.();
        continue;
      }
      if (command.level === lastConfirmedLevel) {
        command.onSuccess?.();
        command.onSettled?.();
        continue;
      }
      try {
        await machineService.setBslWorkLight(command.level);
        if (generation === connectionGeneration) {
          lastConfirmedLevel = command.level;
          command.onSuccess?.();
        }
      } catch (error) {
        if (generation === connectionGeneration) {
          const confirmedOn = lastConfirmedLevel !== null
            ? lastConfirmedLevel !== 'off'
            : command.rollbackOn;
          command.onError?.(error, confirmedOn);
          dropQueuedForGeneration(generation);
          command.onSettled?.();
          break;
        }
      }
      command.onSettled?.();
    }
  } finally {
    inFlight = false;
    const next = queuedEntry as QueuedEntry | null;
    if (next !== null) {
      if (next.generation === connectionGeneration && next.command.canSend()) {
        void drainQueue();
      } else {
        queuedEntry = null;
        next.command.onSettled?.();
      }
    }
  }
}

/** Queue a work-light change, coalescing intermediate values while USB is busy. */
export function enqueueBslWorkLight(command: WorkLightCommand): void {
  if (!command.canSend()) {
    command.onSettled?.();
    return;
  }
  if (!inFlight && lastConfirmedLevel === command.level) {
    command.onSuccess?.();
    command.onSettled?.();
    return;
  }
  if (queuedEntry !== null) {
    queuedEntry.command.onSettled?.();
  }
  queuedEntry = { command, generation: connectionGeneration };
  if (!inFlight) {
    void drainQueue();
  }
}

/**
 * Sync the physical LED once per connection to match the saved state.
 * Safe to call from both app-level connect tracking and the Laser panel.
 */
export function syncBslWorkLightOnConnect(opts: {
  profileId?: string;
  adjustable: boolean;
  canSend: () => boolean;
  onError?: (error: unknown) => void;
}): boolean {
  const key = syncKeyFor(opts.profileId);
  if (syncedConnections.has(key) || inFlightSyncKeys.has(key) || !opts.canSend()) return false;
  const syncGeneration = connectionGeneration;
  inFlightSyncKeys.add(key);
  const stored = loadBslWorkLightState(opts.profileId);
  enqueueBslWorkLight({
    level: targetBslWorkLightLevel(stored.on, stored.brightness, opts.adjustable),
    canSend: opts.canSend,
    onSuccess: () => {
      if (syncGeneration === connectionGeneration) {
        syncedConnections.add(key);
      }
    },
    onSettled: () => {
      if (syncGeneration === connectionGeneration) {
        inFlightSyncKeys.delete(key);
      }
    },
    onError: opts.onError ? (error) => opts.onError?.(error) : undefined,
  });
  return true;
}

/** Clear sync and confirmed state when a connection drops. */
export function clearBslWorkLightConnection(profileId?: string): void {
  connectionGeneration += 1;
  if (profileId === undefined) {
    syncedConnections.clear();
    inFlightSyncKeys.clear();
  } else {
    const key = syncKeyFor(profileId);
    syncedConnections.delete(key);
    inFlightSyncKeys.delete(key);
  }
  lastConfirmedLevel = null;
  if (queuedEntry !== null) {
    queuedEntry.command.onSettled?.();
    queuedEntry = null;
  }
}

/** Drop any queued change that has not started yet (e.g. when a job begins). */
export function cancelQueuedBslWorkLight(): void {
  if (queuedEntry !== null) {
    queuedEntry.command.onSettled?.();
    queuedEntry = null;
  }
}

/** Reset connect-sync and queue state between tests. */
export function resetBslWorkLightSync(): void {
  connectionGeneration += 1;
  syncedConnections.clear();
  inFlightSyncKeys.clear();
  inFlight = false;
  queuedEntry = null;
  lastConfirmedLevel = null;
}
