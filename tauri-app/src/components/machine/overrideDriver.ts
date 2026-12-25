import type { OverrideAction } from '../../types/machine';

/** The range GRBL accepts. It ignores a step past either end. */
export const OVERRIDE_MIN = 10;
export const OVERRIDE_MAX = 200;
export const OVERRIDE_NORMAL = 100;

/** The controller merges equal steps that arrive together, so each one gets time to be read. */
export const STEP_GAP_MS = 40;
/** Fresh status readings to wait for before trusting the reported value. */
const SETTLE_READINGS = 3;
const SETTLE_TIMEOUT_MS = 4000;
const MAX_CORRECTIONS = 2;

const STEP_SIZE: Record<Exclude<OverrideAction, 'reset'>, number> = {
  increase_10: 10,
  decrease_10: -10,
  increase_1: 1,
  decrease_1: -1,
};

export function clampOverride(percent: number): number {
  return Math.min(OVERRIDE_MAX, Math.max(OVERRIDE_MIN, Math.round(percent)));
}

/** The next command toward `to`. It never goes past `to`, so power is never higher than asked for. */
export function nextOverrideStep(from: number, to: number): OverrideAction | null {
  if (from === to) return null;
  if (to === OVERRIDE_NORMAL) return 'reset';
  const distance = to - from;
  if (Math.abs(distance) >= 10) return distance > 0 ? 'increase_10' : 'decrease_10';
  return distance > 0 ? 'increase_1' : 'decrease_1';
}

export type SendOverride = (action: OverrideAction) => Promise<void>;

interface OverrideDriverOptions {
  send: SendOverride;
  /** The value the controller last reported. */
  read: () => number;
  /** Calls back on every fresh status reading, changed or not. Returns the unsubscribe. */
  onReading: (listener: () => void) => () => void;
  /** The value being moved to, or null once the reported value can be shown again. */
  onTarget: (target: number | null) => void;
  onError: (error: unknown) => void;
  /** Whether to finish the steps after the panel has closed. */
  finishAfterClose: () => boolean;
}

/**
 * Moves an override to a chosen percentage. The controller only takes single
 * steps of 10% or 1%, so this sends them one at a time, then compares with what
 * the controller reports. A new target takes over from the one in progress.
 */
export function createOverrideDriver({ send, read, onReading, onTarget, onError, finishAfterClose }: OverrideDriverOptions) {
  let target: number | null = null;
  let running = false;
  let closed = false;
  let wake: (() => void) | null = null;

  /** Waits, ending early on a new target or close. */
  const pause = (ms: number, readings?: number) => new Promise<void>((resolve) => {
    let left = readings ?? 0;
    let unsubscribe = () => {};
    const done = () => {
      clearTimeout(timer);
      unsubscribe();
      wake = null;
      resolve();
    };
    const timer = setTimeout(done, ms);
    if (readings !== undefined) {
      unsubscribe = onReading(() => { if (--left <= 0) done(); });
      wake = done;
    }
  });

  async function run() {
    running = true;
    let corrections = 0;
    let from = read();
    let at = from;
    try {
      while (target !== null && (!closed || finishAfterClose())) {
        const goal: number = target;
        const action = nextOverrideStep(at, goal);
        if (action) {
          await send(action);
          at = action === 'reset' ? OVERRIDE_NORMAL : at + STEP_SIZE[action];
          await pause(STEP_GAP_MS);
          continue;
        }
        if (closed) break;
        await pause(SETTLE_TIMEOUT_MS, SETTLE_READINGS);
        if (closed) break;
        if (target !== goal) { corrections = 0; continue; }
        const reported = read();
        // An unchanged report may simply be late. Repeating the steps could overshoot.
        if (reported === goal || reported === from || corrections >= MAX_CORRECTIONS) break;
        corrections += 1;
        from = reported;
        at = reported;
      }
    } catch (error) {
      if (!closed) onError(error);
    } finally {
      running = false;
      target = null;
      if (!closed) onTarget(null);
    }
  }

  return {
    moveTo(percent: number) {
      if (closed) return;
      const next = clampOverride(percent);
      if (next === target) return;
      target = next;
      onTarget(next);
      if (running) wake?.();
      else void run();
    },
    /** Reports nothing more. A change already under way still reaches its value while the job runs. */
    close() {
      closed = true;
      wake?.();
    },
  };
}
