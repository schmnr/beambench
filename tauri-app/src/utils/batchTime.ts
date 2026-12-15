import type { JobProgress } from '../types/machine';
import type { ProductionRun } from '../types/project';

/** A duration as a clock reading: 0:42, 12:05, 1:03:20. */
export function formatClock(secs: number): string {
  if (!(secs > 0)) return '0:00';

  const totalSeconds = Math.round(secs);
  const hours = Math.floor(totalSeconds / 3600);
  const minutes = Math.floor((totalSeconds % 3600) / 60);
  const seconds = (totalSeconds % 60).toString().padStart(2, '0');
  return hours > 0
    ? `${hours}:${minutes.toString().padStart(2, '0')}:${seconds}`
    : `${minutes}:${seconds}`;
}

export interface BatchTime {
  /** Laser time so far, in seconds: the counted parts plus the running one. */
  elapsedSecs: number;
  /** Laser time still to come, or null when it cannot be told. */
  remainingSecs: number | null;
}

/**
 * Laser time of a counted batch. Time left is the parts still wanted at the
 * average of the parts done so far; during the first part it is that job's
 * own estimate. Loading time between parts is not laser time and is left out.
 * `waitSecs` is added once per part that still has to start.
 */
export function batchTime(
  production: ProductionRun,
  job: Pick<JobProgress, 'state' | 'elapsed_secs' | 'estimated_remaining_secs' | 'part'> | null,
  waitSecs = 0,
): BatchTime | null {
  const doneSecs = (production.laser_ms ?? 0) / 1000;
  const running = job?.part && (job.state === 'running' || job.state === 'paused') ? job : null;
  const runningSecs = running ? Math.max(0, running.elapsed_secs) : 0;
  if (doneSecs <= 0 && !running) return null;

  const elapsedSecs = doneSecs + runningSecs;
  const left = production.parts_wanted - production.parts_done;
  if (production.parts_wanted <= 0 || left <= 0) return { elapsedSecs, remainingSecs: null };

  const perPart = production.parts_done > 0 && doneSecs > 0
    ? doneSecs / production.parts_done
    : running
      ? runningSecs + Math.max(0, running.estimated_remaining_secs)
      : null;
  if (perPart === null) return { elapsedSecs, remainingSecs: null };

  const toStart = running ? left - 1 : left;
  const remainingSecs = Math.max(0, left * perPart - runningSecs) + toStart * Math.max(0, waitSecs);
  return { elapsedSecs, remainingSecs };
}
