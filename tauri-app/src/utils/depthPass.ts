import type { TFunction } from 'i18next';
import type { JobProgress } from '../types/machine';

/**
 * Where a sliced depth job is: "Pass 3 of 300", with the round in front when
 * Global passes repeats the layer. `stopped` gives the message shown after a
 * job ends early.
 */
export function depthPassText(
  t: TFunction,
  depthPass: NonNullable<JobProgress['depth_pass']>,
  stopped = false,
): string {
  const key = stopped ? 'depth_stopped' : 'depth_pass';
  const { pass, total, round } = depthPass;
  return round && round.of > 1
    ? t(`panels.machine.job_progress.${key}_round`, { pass, total, round: round.round, rounds: round.of })
    : t(`panels.machine.job_progress.${key}`, { pass, total });
}
