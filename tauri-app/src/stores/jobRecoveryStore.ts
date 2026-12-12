import { create } from 'zustand';
import { jobContinueRefusal, jobRecoveryService } from '../services/jobRecoveryService';
import type {
  ContinueBlocker,
  JobContinuePlan,
  JobRecoverySummary,
} from '../types/jobRecovery';
import { wrapBackendError } from '../i18n/errors';
import { useMachineStore } from './machineStore';
import { useNotificationStore } from './notificationStore';

export type JobRecoveryPhase = 'idle' | 'homing' | 'checking' | 'choosing' | 'starting';
export type JobRecoveryError = ContinueBlocker | 'nothing_left';

/** How long to wait for the laser to report that it finished homing. */
const HOME_WAIT_MS = 120_000;

interface JobRecoveryState {
  summary: JobRecoverySummary | null;
  phase: JobRecoveryPhase;
  plan: JobContinuePlan | null;
  /** Index into `plan.restart_points`. */
  selected: number;
  error: JobRecoveryError | null;

  refresh: () => Promise<void>;
  discard: () => Promise<void>;
  beginContinue: () => Promise<void>;
  select: (index: number) => void;
  startHere: () => Promise<void>;
  /** Trace, laser off, the part of the job still to burn from the chosen point. */
  frameRemaining: () => Promise<void>;
  cancelChoosing: () => void;
  /** The backend reported `machine.homed`. */
  notifyHomed: () => void;
  /** Homing will not finish: the laser disconnected. */
  notifyHomeAborted: () => void;
}

let homeWaiter: ((homed: boolean) => void) | null = null;

function resolveHomeWaiter(homed: boolean) {
  const waiter = homeWaiter;
  homeWaiter = null;
  waiter?.(homed);
}

type MachineSnapshot = ReturnType<typeof useMachineStore.getState>;

/** The controller reports an alarm. The session state alone stays 'alarm' while it homes. */
function inAlarm(state: MachineSnapshot): boolean {
  return state.machineStatus
    ? state.machineStatus.run_state === 'alarm'
    : state.sessionState === 'alarm';
}

/**
 * Resolves true when the laser reports it is homed, false on timeout,
 * disconnect, or an alarm that starts after the wait began. Homing usually
 * starts from an alarm (a stopped laser is locked until it homes), so only
 * a change into alarm counts: homing failed.
 */
function waitForHomed(): Promise<boolean> {
  resolveHomeWaiter(false);
  return new Promise<boolean>((resolve) => {
    let unsubscribe: () => void = () => {};
    const timer = setTimeout(() => resolveHomeWaiter(false), HOME_WAIT_MS);
    homeWaiter = (homed) => {
      clearTimeout(timer);
      unsubscribe();
      resolve(homed);
    };
    let alarmed = inAlarm(useMachineStore.getState());
    unsubscribe = useMachineStore.subscribe((state) => {
      if (state.sessionState === 'disconnected') {
        resolveHomeWaiter(false);
        return;
      }
      const alarm = inAlarm(state);
      if (alarm && !alarmed) {
        resolveHomeWaiter(false);
      }
      alarmed = alarm;
    });
  });
}

/** Bumped whenever a flow starts or is abandoned, so late results are dropped. */
let flow = 0;

function reportFailure(error: unknown) {
  const text = error instanceof Error ? error.message : typeof error === 'string' ? error : JSON.stringify(error);
  useNotificationStore.getState().push(wrapBackendError(String(text)), 'error');
}

type StoreSet = (partial: Partial<JobRecoveryState>) => void;

/** Home, wait for `machine.homed`, check the laser, and offer the restart points. */
async function runContinue(mine: number, set: StoreSet, get: () => JobRecoveryState) {
  const keepLine = get().plan?.restart_points[get().selected]?.line ?? null;
  set({ phase: 'homing', error: null });
  const homed = waitForHomed();
  await useMachineStore.getState().home();
  if (useMachineStore.getState().error) {
    resolveHomeWaiter(false);
  }
  const ok = await homed;
  if (mine !== flow) return;
  if (!ok) {
    set({ phase: 'idle', plan: null });
    return;
  }
  set({ phase: 'checking' });
  try {
    const plan = await jobRecoveryService.check();
    if (mine !== flow) return;
    const kept = keepLine === null
      ? -1
      : plan.restart_points.findIndex((point) => point.line === keepLine);
    set({
      phase: 'choosing',
      plan,
      selected: kept >= 0 ? kept : plan.suggested,
      error: null,
    });
  } catch (e) {
    if (mine !== flow) return;
    const refusal = jobContinueRefusal(e);
    if (refusal.nothingLeft) {
      set({ phase: 'idle', plan: null, summary: null, error: 'nothing_left' });
    } else {
      set({ phase: 'idle', plan: null, error: refusal.blocker });
      if (!refusal.blocker) reportFailure(e);
    }
  }
}

export const useJobRecoveryStore = create<JobRecoveryState>((set, get) => ({
  summary: null,
  phase: 'idle',
  plan: null,
  selected: 0,
  error: null,

  refresh: async () => {
    try {
      const summary = await jobRecoveryService.get();
      const current = get().summary;
      const sameJob = summary !== null
        && current !== null
        && summary.job_id !== null
        && summary.job_id === current.job_id;
      if (sameJob) {
        set({ summary });
      } else {
        // A different (or no) job: nothing from the old card applies.
        flow += 1;
        resolveHomeWaiter(false);
        set({ summary, phase: 'idle', plan: null, selected: 0, error: null });
      }
    } catch {
      // The card is optional: a failed read must not disturb the panel.
    }
  },

  discard: async () => {
    flow += 1;
    resolveHomeWaiter(false);
    try {
      await jobRecoveryService.discard();
    } catch {
      // The flow above was abandoned, so nothing else leaves its phase.
      set({ phase: 'idle', plan: null });
      // Show what is really still saved.
      await get().refresh();
      return;
    }
    set({ summary: null, plan: null, phase: 'idle', selected: 0, error: null });
    useMachineStore.getState().dismissJobFailure();
  },

  beginContinue: async () => {
    const { phase } = get();
    if (phase === 'homing' || phase === 'checking' || phase === 'starting') return;
    flow += 1;
    await runContinue(flow, set, get);
  },

  select: (index) => set({ selected: index }),

  startHere: async () => {
    const { plan, selected, phase } = get();
    const point = plan?.restart_points[selected];
    if (!point || phase !== 'choosing') return;
    flow += 1;
    const mine = flow;
    set({ phase: 'starting', error: null });
    try {
      await jobRecoveryService.start(point.line);
      // The job is running again: the note about its earlier stop is stale.
      useMachineStore.getState().dismissJobFailure();
      if (mine !== flow) return;
      set({ phase: 'idle', plan: null, summary: null });
    } catch (e) {
      if (mine !== flow) return;
      const refusal = jobContinueRefusal(e);
      if (refusal.needsHome) {
        await runContinue(mine, set, get);
      } else if (refusal.nothingLeft) {
        set({ phase: 'idle', plan: null, summary: null, error: 'nothing_left' });
      } else {
        set({ phase: 'idle', plan: null, error: refusal.blocker });
        if (!refusal.blocker) reportFailure(e);
      }
    }
  },

  frameRemaining: async () => {
    const { plan, selected, phase } = get();
    const point = plan?.restart_points[selected];
    if (!point || phase !== 'choosing') return;
    flow += 1;
    const mine = flow;
    try {
      const progress = await jobRecoveryService.frame(point.line);
      if (mine !== flow) return;
      // Like any frame: the machine store follows it, and the choice stays open.
      useMachineStore.setState({ jobProgress: progress, activeJobPurpose: 'frame' });
    } catch (e) {
      if (mine !== flow) return;
      const refusal = jobContinueRefusal(e);
      if (refusal.needsHome) {
        await runContinue(mine, set, get);
      } else if (refusal.nothingLeft) {
        set({ phase: 'idle', plan: null, summary: null, error: 'nothing_left' });
      } else if (refusal.blocker) {
        set({ phase: 'idle', plan: null, error: refusal.blocker });
      } else {
        // Nothing about the saved job changed: keep the choice open.
        reportFailure(e);
      }
    }
  },

  cancelChoosing: () => {
    flow += 1;
    set({ phase: 'idle', plan: null, selected: 0 });
  },

  notifyHomed: () => resolveHomeWaiter(true),
  notifyHomeAborted: () => resolveHomeWaiter(false),
}));
