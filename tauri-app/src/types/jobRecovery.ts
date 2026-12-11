// Mirrors beambench-service ops/job_recovery (continue_job.rs, eligibility.rs).

import type { PreviewData } from './preview';

export type ContinueBlocker =
  | 'not_grbl'
  | 'no_home_switches'
  | 'not_homed'
  | 'rotary'
  | 'z_moves'
  | 'relative_coordinates'
  | 'custom_gcode_moves'
  | 'job_content'
  | 'different_machine'
  | 'position_mismatch'
  | 'offset_changed'
  | 'settings_changed'
  | 'file_damaged'
  | 'unsupported_version';

export const CONTINUE_BLOCKERS: readonly ContinueBlocker[] = [
  'not_grbl',
  'no_home_switches',
  'not_homed',
  'rotary',
  'z_moves',
  'relative_coordinates',
  'custom_gcode_moves',
  'job_content',
  'different_machine',
  'position_mismatch',
  'offset_changed',
  'settings_changed',
  'file_damaged',
  'unsupported_version',
];

/** The fields are null when the saved files cannot be read. */
export interface JobRecoverySummary {
  job_id: string | null;
  project_name: string | null;
  percent_done: number | null;
  stopped_at: string | null;
  blocker: ContinueBlocker | null;
}

export interface RestartPointView {
  line: number;
  sequence: number;
  fraction: number;
}

export interface JobContinuePlan {
  preview: PreviewData;
  restart_points: RestartPointView[];
  suggested: number;
}

/** Why a continue check or start was refused, read from the error details. */
export interface JobContinueRefusal {
  blocker: ContinueBlocker | null;
  needsHome: boolean;
  nothingLeft: boolean;
}
