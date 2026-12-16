import { useMachineStore } from '../../stores/machineStore';
import type { JobState, MachineRunState, SessionState } from '../../types/machine';

// One state grammar for every machine indicator (top bar pill, status
// surfaces, panels). These must stay theme tokens (see
// machineStateThemeGuard.test.ts): hardcoded hex values rendered as ~2:1
// contrast text on the light theme.

export type StateTone = 'neutral' | 'busy' | 'ready' | 'running' | 'paused' | 'alarm';

const SESSION_TONES: Record<SessionState, StateTone> = {
  disconnected: 'neutral',
  connecting: 'busy',
  transport_open: 'busy',
  waiting_for_banner: 'busy',
  validating: 'busy',
  ready: 'ready',
  running: 'running',
  paused: 'paused',
  alarm: 'alarm',
  error: 'alarm',
};

/** Run states in which a ready machine is moving (jogging, homing, streaming, checking). */
const MOVING_RUN_STATES: ReadonlySet<MachineRunState> = new Set<MachineRunState>(['run', 'jog', 'home', 'check']);

/**
 * Colour role for a machine state. An alarm run state wins; hold or door means
 * paused; a ready machine that is moving reads as running. A session that is
 * not ready keeps its own tone, so a stale run state never turns it teal.
 */
export function stateTone(session: SessionState, run?: MachineRunState | null): StateTone {
  if (run === 'alarm') return 'alarm';
  if (run === 'hold' || run === 'door') return 'paused';
  if (session === 'ready' && run && MOVING_RUN_STATES.has(run)) return 'running';
  return SESSION_TONES[session] ?? 'neutral';
}

/**
 * Show a controller hold immediately, even before the next job/session poll.
 * A stale run state must never replace a disconnected or alarm label.
 */
export function movingRunState(
  session: SessionState,
  run?: MachineRunState | null,
): MachineRunState | null {
  if ((session === 'ready' || session === 'running' || session === 'paused')
    && (run === 'hold' || run === 'door')) return run;
  return session === 'ready' && run && MOVING_RUN_STATES.has(run) ? run : null;
}

export const STATE_TONE_DOT_CLASS: Record<StateTone, string> = {
  neutral: 'bg-bb-text-dim',
  busy: 'bg-bb-text-dim animate-pulse motion-reduce:animate-none',
  ready: 'bg-bb-state-ready',
  running: 'bg-bb-accent',
  paused: 'bg-bb-warning',
  alarm: 'bg-bb-error',
};

export const STATE_TONE_TEXT_CLASS: Record<StateTone, string> = {
  neutral: 'text-bb-text-muted',
  busy: 'text-bb-text-muted',
  ready: 'text-bb-success-fg',
  running: 'text-bb-accent',
  paused: 'text-bb-warning-fg',
  alarm: 'text-bb-error-fg',
};

const RUN_STATE_TONES: Record<MachineRunState, StateTone> = {
  idle: 'ready',
  run: 'running',
  hold: 'paused',
  jog: 'running',
  home: 'running',
  alarm: 'alarm',
  door: 'paused',
  sleep: 'neutral',
  check: 'running',
  unknown: 'neutral',
};

const JOB_STATE_TONES: Record<JobState, StateTone> = {
  idle: 'neutral',
  preparing: 'running',
  ready_to_run: 'running',
  running: 'running',
  paused: 'paused',
  completed: 'ready',
  failed: 'alarm',
  cancelled: 'neutral',
};

function mapValues<K extends string>(tones: Record<K, StateTone>, classes: Record<StateTone, string>): Record<K, string> {
  return Object.fromEntries(
    Object.entries(tones).map(([key, tone]) => [key, classes[tone as StateTone]]),
  ) as Record<K, string>;
}

export const RUN_STATE_TEXT_CLASSES: Record<MachineRunState, string> = mapValues(RUN_STATE_TONES, STATE_TONE_TEXT_CLASS);

export const JOB_STATE_TEXT_CLASSES: Record<JobState, string> = mapValues(JOB_STATE_TONES, STATE_TONE_TEXT_CLASS);

/** Fill of the job progress bar: teal while running, amber while paused. */
export const JOB_STATE_FILL_CLASSES: Record<JobState, string> = mapValues(JOB_STATE_TONES, STATE_TONE_DOT_CLASS);

export const SESSION_STATE_DOT_CLASSES: Record<SessionState, string> = mapValues(SESSION_TONES, STATE_TONE_DOT_CLASS);

/** Colour role of the machine in the machine store (session and run state). */
export function useMachineTone(): StateTone {
  const sessionState = useMachineStore((s) => s.sessionState);
  const runState = useMachineStore((s) => s.machineStatus?.run_state ?? null);
  return stateTone(sessionState, runState);
}
