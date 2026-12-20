import type { MachineProfile } from '../../types/machine';

type FocusCapabilities =
  | { method: 'manual'; zMoves: boolean }
  | {
      method: 'saved_camera_height';
      zMoves: true;
      lift: { axis: number; halfMmPulses: number };
      preparation: 'center_mirrors';
      verification: 'repeated_height';
      reference: 'per_source';
    };

/** Select controls from calibrated hardware. A motorized Z axis by itself
 * doesn't provide a height measurement or permission to move automatically. */
export function focusCapabilities(profile?: MachineProfile | null): FocusCapabilities {
  const galvo = profile?.galvo;
  const axis = galvo?.g3_z_axis_index;
  const step = galvo?.g3_lift_half_mm_pulses;
  if (profile?.firmware_type.toLowerCase() === 'bsl' && !profile.rotary_enabled &&
      galvo && !galvo.other_bsl_machine && (axis === 0 || axis === 1) &&
      step && Number.isInteger(step) && Math.abs(step) <= 6400) {
    return {
      method: 'saved_camera_height',
      zMoves: true,
      lift: { axis, halfMmPulses: step },
      preparation: 'center_mirrors',
      verification: 'repeated_height',
      reference: 'per_source',
    };
  }
  return { method: 'manual', zMoves: !!profile?.supports_z_moves };
}

export function focusCalibration(
  reference: { height_table: boolean; sources: string[] } | null,
  source: string,
) {
  if (!reference) return 'unknown';
  if (!reference.height_table) return 'missing_table';
  return reference.sources.includes(source) ? 'ready' : 'needs_reference';
}
