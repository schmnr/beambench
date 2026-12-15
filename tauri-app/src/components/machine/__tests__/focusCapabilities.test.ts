import { expect, it } from 'vitest';
import type { MachineProfile } from '../../../types/machine';
import { focusCapabilities, focusCalibration } from '../focusCapabilities';

it('reserves camera focus for a calibrated flat galvo laser', () => {
  const profile = {
    firmware_type: 'bsl',
    galvo: { g3_z_axis_index: 1, g3_lift_half_mm_pulses: -3200 },
  } as MachineProfile;
  expect(focusCapabilities(profile).method).toBe('saved_camera_height');
  expect(focusCapabilities({ ...profile, rotary_enabled: true }).method).toBe('manual');
  expect(focusCapabilities({ ...profile, firmware_type: 'jcz' }).method).toBe('manual');
  expect(focusCapabilities({ ...profile, galvo: { ...profile.galvo!, other_bsl_machine: true } }).method).toBe('manual');
  expect(focusCapabilities({ ...profile, firmware_type: 'grbl', supports_z_moves: true }))
    .toEqual({ method: 'manual', zMoves: true });
});

it('requires a table and a reference for the requested source', () => {
  expect(focusCalibration(null, 'fiber')).toBe('unknown');
  const data = { height_table: true, sources: ['fiber'] };
  expect(focusCalibration({ ...data, height_table: false }, 'fiber')).toBe('missing_table');
  expect(focusCalibration(data, 'diode')).toBe('needs_reference');
  expect(focusCalibration(data, 'fiber')).toBe('ready');
});
