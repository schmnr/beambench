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
  onError?: (error: unknown, confirmedOn?: boolean) => void;
}

/** Connections already synced to the saved light state since last disconnect. */
const syncedConnections = new Set<string>();
let inFlight = false;
let queuedCommand: WorkLightCommand | null = null;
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
  } catch {
    // Storage can be disabled; the setting still holds for this session.
  }
}

function syncKeyFor(profileId?: string): string {
  return profileId ?? '';
}

async function drainQueue(): Promise<void> {
  inFlight = true;
  try {
    while (queuedCommand !== null) {
      const command = queuedCommand;
      queuedCommand = null;
      if (!command.canSend()) continue;
      if (command.level === lastConfirmedLevel) continue;
      try {
        await machineService.setBslWorkLight(command.level);
        lastConfirmedLevel = command.level;
      } catch (error) {
        const confirmedOn = lastConfirmedLevel !== null
          ? lastConfirmedLevel !== 'off'
          : command.rollbackOn;
        command.onError?.(error, confirmedOn);
        queuedCommand = null;
        break;
      }
    }
  } finally {
    inFlight = false;
    if (queuedCommand !== null && queuedCommand.canSend()) {
      void drainQueue();
    }
  }
}

/** Queue a work-light change, coalescing intermediate values while USB is busy. */
export function enqueueBslWorkLight(command: WorkLightCommand): void {
  if (!command.canSend()) return;
  if (!inFlight && lastConfirmedLevel === command.level) return;
  queuedCommand = command;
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
  if (syncedConnections.has(key) || !opts.canSend()) return false;
  syncedConnections.add(key);
  const stored = loadBslWorkLightState(opts.profileId);
  enqueueBslWorkLight({
    level: targetBslWorkLightLevel(stored.on, stored.brightness, opts.adjustable),
    canSend: opts.canSend,
    onError: opts.onError ? (error) => opts.onError?.(error) : undefined,
  });
  return true;
}

/** Clear sync and confirmed state when a connection drops. */
export function clearBslWorkLightConnection(profileId?: string): void {
  if (profileId === undefined) {
    syncedConnections.clear();
  } else {
    syncedConnections.delete(syncKeyFor(profileId));
  }
  lastConfirmedLevel = null;
  queuedCommand = null;
}

/** Drop any queued change that has not started yet (e.g. when a job begins). */
export function cancelQueuedBslWorkLight(): void {
  queuedCommand = null;
}

/** Reset connect-sync and queue state between tests. */
export function resetBslWorkLightSync(): void {
  syncedConnections.clear();
  inFlight = false;
  queuedCommand = null;
  lastConfirmedLevel = null;
}
