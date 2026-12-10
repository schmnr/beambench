import type { MachineProfile } from '../types/machine';
import type { Project, StartFromMode } from '../types/project';

type RotaryProfile = Pick<MachineProfile, 'rotary_enabled' | 'galvo'>;

/**
 * A rotary on a gantry laser always starts where the laser head is, so the
 * attachment is anchored to the controller's live position. The backend
 * applies the same rule. The project keeps its own choice for when rotary is
 * switched off again. A galvo always marks at its absolute coordinates.
 */
export function rotaryUsesCurrentPosition(profile: RotaryProfile | null | undefined): boolean {
  return profile?.rotary_enabled === true && !profile.galvo;
}

/** The Start From mode a job, frame or preview actually uses. */
export function effectiveStartFrom(
  project: Pick<Project, 'start_from'> | null | undefined,
  profile: RotaryProfile | null | undefined,
): StartFromMode {
  if (rotaryUsesCurrentPosition(profile)) return 'current_position';
  return project?.start_from ?? 'absolute_coords';
}
