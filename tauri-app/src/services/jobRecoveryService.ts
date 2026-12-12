import { invoke } from './invoke';
import {
  CONTINUE_BLOCKERS,
  type ContinueBlocker,
  type JobContinuePlan,
  type JobContinueRefusal,
  type JobRecoverySummary,
} from '../types/jobRecovery';
import type { JobProgress } from '../types/machine';

export const jobRecoveryService = {
  async get(): Promise<JobRecoverySummary | null> {
    return invoke<JobRecoverySummary | null>('get_job_recovery');
  },

  async discard(): Promise<void> {
    return invoke<void>('discard_job_recovery');
  },

  async check(): Promise<JobContinuePlan> {
    return invoke<JobContinuePlan>('check_job_continue');
  },

  async start(restartLine: number): Promise<JobProgress> {
    return invoke<JobProgress>('start_job_continue', { restartLine });
  },

  /** Trace the part of the job still to burn, laser off. */
  async frame(restartLine: number): Promise<JobProgress> {
    return invoke<JobProgress>('frame_job_continue_remainder', { restartLine });
  },
};

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null;
}

function errorRecord(error: unknown): Record<string, unknown> | null {
  if (isRecord(error) && !(error instanceof Error)) return error;
  const text = error instanceof Error ? error.message : typeof error === 'string' ? error : null;
  if (text === null) return null;
  try {
    const parsed: unknown = JSON.parse(text);
    return isRecord(parsed) ? parsed : null;
  } catch {
    return null;
  }
}

/**
 * Pull the reason a continue was refused out of a caught error. The commands
 * return the structured service error, so `details` arrives as an object.
 */
export function jobContinueRefusal(error: unknown): JobContinueRefusal {
  const details = errorRecord(error)?.details;
  const record = isRecord(details) ? details : {};
  const blocker = CONTINUE_BLOCKERS.find((candidate: ContinueBlocker) => candidate === record.blocker);
  return {
    blocker: blocker ?? null,
    needsHome: record.needs_home === true,
    nothingLeft: record.nothing_left === true,
  };
}
