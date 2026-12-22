import type { MachineProfile } from '../types/machine';

export function cloneProfile(profile: MachineProfile): MachineProfile {
  return {
    ...profile,
    ...(profile.scanning_offsets
      ? { scanning_offsets: profile.scanning_offsets.map((entry) => ({ ...entry })) }
      : {}),
    ...(profile.gcode_sources
      ? { gcode_sources: profile.gcode_sources.map((source) => ({ ...source })) }
      : {}),
  };
}

// The desktop omits an unset override when it serializes the saved profile,
// while the unit selector represents the same app default with null.
export function sameProfileSnapshot(draft: MachineProfile, saved?: MachineProfile): boolean {
  if (!saved) return false;
  const {
    speed_time_unit: a,
    serial_dtr_mode: dtrA,
    grbl_jog_mode: jogA,
    ...draftFields
  } = draft;
  const {
    speed_time_unit: b,
    serial_dtr_mode: dtrB,
    grbl_jog_mode: jogB,
    ...savedFields
  } = saved;
  return (
    (a ?? null) === (b ?? null) &&
    (dtrA ?? 'auto') === (dtrB ?? 'auto') &&
    (jogA ?? 'auto') === (jogB ?? 'auto') &&
    JSON.stringify(draftFields) === JSON.stringify(savedFields)
  );
}
