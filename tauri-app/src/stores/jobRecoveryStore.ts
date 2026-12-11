import { create } from 'zustand';
import { jobContinueRefusal, jobRecoveryService } from '../services/jobRecoveryService';
import type {
  ContinueBlocker,
  JobContinuePlan,
  JobRecoverySummary,
} from '../types/jobRecovery';
import { useMachineStore } from './machineStore';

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

/** Resolves true when the laser reports it is homed, false on timeout, alarm or disconnect. */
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
    unsubscribe = useMachineStore.subscribe((state) => {
      if (state.sessionState === 'alarm' || state.sessionState === 'disconnected') {
        resolveHomeWaiter(false);
      }
    });
  });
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
      set({ summary, ...(summary ? {} : { error: null }) });
    } catch {
      // The card is optional: a failed read must not disturb the panel.
    }
  },

  discard: async () => {
    resolveHomeWaiter(false);
    try {
      await jobRecoveryService.discard();
    } catch {
      // Show what is really still saved.
      await get().refresh();
      return;
    }
    set({ summary: null, plan: null, phase: 'idle', selected: 0, error: null });
    useMachineStore.getState().dismissJobFailure();
  },

  beginContinue: async () => {
    const keepLine = get().plan?.restart_points[get().selected]?.line ?? null;
    set({ phase: 'homing', error: null });
    const homed = waitForHomed();
    await useMachineStore.getState().home();
    if (useMachineStore.getState().error) {
      resolveHomeWaiter(false);
    }
    if (!(await homed)) {
      set({ phase: 'idle', plan: null });
      return;
    }
    set({ phase: 'checking' });
    try {
      const plan = await jobRecoveryService.check();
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
      const refusal = jobContinueRefusal(e);
      if (refusal.nothingLeft) {
        set({ phase: 'idle', plan: null, summary: null, error: 'nothing_left' });
      } else {
        set({ phase: 'idle', plan: null, error: refusal.blocker });
      }
    }
  },

  select: (index) => set({ selected: index }),

  startHere: async () => {
    const { plan, selected } = get();
    const point = plan?.restart_points[selected];
    if (!point) return;
    set({ phase: 'starting', error: null });
    try {
      await jobRecoveryService.start(point.line);
      set({ phase: 'idle', plan: null, summary: null });
    } catch (e) {
      const refusal = jobContinueRefusal(e);
      if (refusal.needsHome) {
        set({ phase: 'choosing' });
        await get().beginContinue();
      } else if (refusal.nothingLeft) {
        set({ phase: 'idle', plan: null, summary: null, error: 'nothing_left' });
      } else {
        set({ phase: 'idle', plan: null, error: refusal.blocker });
      }
    }
  },

  cancelChoosing: () => set({ phase: 'idle', plan: null, selected: 0 }),

  notifyHomed: () => resolveHomeWaiter(true),
  notifyHomeAborted: () => resolveHomeWaiter(false),
}));
