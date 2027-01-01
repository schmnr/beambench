import { expect, it } from 'vitest';
import type { MachineProfile } from '../../../types/machine';
import { focusCapabilities, focusCalibration } from '../focusCapabilities';

it('reserves camera focus for a calibrated flat galvo laser', () => {
  const profile = {
    firmware_type: 'bsl',
    galvo: { g3_z_axis_index: 1, g3_lift_half_mm_pulses: -3200 },
  } as MachineProfile;
  expect(focusCapabilities(profile).method).toBe('saved_camera_height');
  expect(focusCapabilities({ ...profile, preset_id: 'mecpow_x1_galvo', supports_z_moves: true }))
    .toEqual({ method: 'manual', zMoves: false });
  expect(focusCapabilities({ ...profile, galvo: { ...profile.galvo!, relative_lift_blocked: true } }))
    .toEqual({ method: 'manual', zMoves: false });
  expect(focusCapabilities({ ...profile, rotary_enabled: true }).method).toBe('manual');
  expect(focusCapabilities({ ...profile, firmware_type: 'jcz' }).method).toBe('manual');
  expect(focusCapabilities({ ...profile, galvo: { ...profile.galvo!, other_bsl_machine: true } }).method).toBe('manual');
  expect(focusCapabilities({ ...profile, firmware_type: 'grbl', supports_z_moves: true }))
    .toEqual({ method: 'manual', zMoves: true });
});

it('offers the focus pin only on the Two Trees TS2 models that have one', () => {
  const profile = (preset_id: string | null) =>
    ({ firmware_type: 'grbl', supports_z_moves: false, preset_id }) as MachineProfile;
  for (const id of ['twotrees_ts2_10w', 'twotrees_ts2_20w']) {
    expect(focusCapabilities(profile(id)).method, id).toBe('focus_pin');
  }
  for (const id of ['twotrees_ts2_40w', 'twotrees_ts2_20w_max', 'twotrees_ts2_40w_max', 'twotrees_ts1_mini', null]) {
    expect(focusCapabilities(profile(id)).method, String(id)).toBe('manual');
  }
});

it('requires a table and a reference for the requested source', () => {
  expect(focusCalibration(null, 'fiber')).toBe('unknown');
  const data = { height_table: true, sources: ['fiber'] };
  expect(focusCalibration({ ...data, height_table: false }, 'fiber')).toBe('missing_table');
  expect(focusCalibration(data, 'diode')).toBe('needs_reference');
  expect(focusCalibration(data, 'fiber')).toBe('ready');
});
