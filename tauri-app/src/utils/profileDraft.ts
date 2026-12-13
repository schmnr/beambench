import type { MachineProfile } from '../types/machine';

export function cloneProfile(profile: MachineProfile): MachineProfile {
  return {
    ...profile,
    ...(profile.scanning_offsets
      ? { scanning_offsets: profile.scanning_offsets.map((entry) => ({ ...entry })) }
      : {}),
  };
}

// The desktop omits an unset override when it serializes the saved profile,
// while the unit selector represents the same app default with null.
export function sameProfileSnapshot(draft: MachineProfile, saved?: MachineProfile): boolean {
  if (!saved) return false;
  const { speed_time_unit: a, ...draftFields } = draft;
  const { speed_time_unit: b, ...savedFields } = saved;
  return (a ?? null) === (b ?? null) && JSON.stringify(draftFields) === JSON.stringify(savedFields);
}
