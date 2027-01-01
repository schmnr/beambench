import { relativeLiftBlocked } from '../../utils/machineCapabilities';
import type { MachineProfile } from '../../types/machine';

type FocusCapabilities =
  | { method: 'manual'; zMoves: boolean }
  /** A pin under the laser head finds the material, driven by the laser itself. */
  | { method: 'focus_pin'; zMoves: boolean }
  | {
      method: 'saved_camera_height';
      zMoves: true;
      lift: { axis: number; halfMmPulses: number };
      verification: 'repeated_height';
      reference: 'per_source';
    };

/** Same list as FOCUS_PIN_PRESETS in the backend, which has the final say. */
const FOCUS_PIN_PRESETS = new Set(['twotrees_ts2_10w', 'twotrees_ts2_20w']);

/** Select controls from calibrated hardware. A motorized Z axis by itself
 * doesn't provide a height measurement or permission to move automatically. */
export function focusCapabilities(profile?: MachineProfile | null): FocusCapabilities {
  // Ruida can sequence table offsets in live jobs, but cannot run the GRBL focus sweep.
  if (relativeLiftBlocked(profile) || profile?.firmware_type.toLowerCase() === 'ruida') return { method: 'manual', zMoves: false };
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
      verification: 'repeated_height',
      reference: 'per_source',
    };
  }
  const method = FOCUS_PIN_PRESETS.has(profile?.preset_id ?? '') ? 'focus_pin' : 'manual';
  return { method, zMoves: !!profile?.supports_z_moves };
}

export function focusCalibration(
  reference: { height_table: boolean; sources: string[] } | null,
  source: string,
) {
  if (!reference) return 'unknown';
  if (!reference.height_table) return 'missing_table';
  return reference.sources.includes(source) ? 'ready' : 'needs_reference';
}
