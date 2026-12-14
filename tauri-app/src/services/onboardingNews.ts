import { useRemoteHostStore } from '../stores/remoteHostStore';
import type { RememberedLaser } from '../types/onboarding';
import { invoke } from './invoke';
import { onboardingService } from './onboardingService';

export type OnboardingStepKind =
  | 'read_status'
  | 'cold_start_status'
  | 'stop'
  | 'wait_job'
  | 'beam_off_job'
  | 'low_power_mark';

export interface LaserNews {
  laser_id: string;
  new_steps: OnboardingStepKind[];
  new_recording_requests: {
    id: string;
    title_key: string;
    instruction_key: string;
    max_seconds: number;
  }[];
}

export interface StartupNotice {
  laser: RememberedLaser;
  news: LaserNews;
}

export async function loadStartupNotice(): Promise<StartupNotice | null> {
  if (useRemoteHostStore.getState().enabled) return null;
  const items = await invoke<LaserNews[]>('onboarding_news');
  if (!items.length || useRemoteHostStore.getState().enabled) return null;

  // A laser can be forgotten between the news check and loading its name.
  const lasers = await onboardingService.listLasers();
  for (const news of items) {
    const laser = lasers.find((candidate) => candidate.id === news.laser_id);
    if (laser) return { laser, news };
  }
  return null;
}
