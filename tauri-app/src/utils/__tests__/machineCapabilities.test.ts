import { describe, expect, it } from 'vitest';
import { makeMachineProfile } from '../../test-utils/projectFixtures';
import { machineCapabilities } from '../machineCapabilities';

const galvo = makeMachineProfile({
  firmware_type: 'bsl',
  galvo: {
    field_width_mm: 110, field_height_mm: 110, swap_xy: false, flip_x: false, flip_y: false,
    sources: [
      { id: 'red', kind: 'fiber', frequency_khz_min: 20, frequency_khz_max: 100, pulse_widths_ns: [50, 100] },
      { id: 'blue', kind: 'diode' },
    ],
  },
});

describe('machine capabilities', () => {
  it('resolves inherited and explicit sources without substituting an unknown id', () => {
    const features = machineCapabilities(galvo);
    expect(features.powerStep()).toBe(1);
    expect(features.powerStep({ source_id: 'blue' })).toBe(0.01);
    expect(features.acceptsRecipe({ frequency_khz: 35, pulse_width_ns: 50 })).toBe(true);
    expect(features.acceptsRecipe({ frequency_khz: 105 })).toBe(false);
    expect(features.acceptsRecipe({ source_id: 'blue', pulse_width_ns: 50 })).toBe(false);
    expect(features.acceptsRecipe({ source_id: 'missing' })).toBe(false);
  });

  it('offers slices to GRBL gantries and keeps unsupported controllers out', () => {
    const profile = makeMachineProfile();
    for (const model of ['grbl', 'fluid_nc', 'grbl_hal'] as const) {
      expect(machineCapabilities(profile, model).depthMap).toBe(true);
    }
    for (const model of ['marlin', 'ruida', 'laser_pecker'] as const) {
      expect(machineCapabilities(profile, model).depthMap).toBe(false);
    }
    expect(machineCapabilities().depthMap).toBe(false);
  });

  it('distinguishes controller support from the source type', () => {
    const runtime = { can_pause_resume: true, supports_rotary: true };
    const bsl = machineCapabilities(galvo, 'bsl', runtime);
    const jcz = machineCapabilities({ ...galvo, firmware_type: 'jcz' }, 'jcz_lmc', runtime);
    expect(bsl).toMatchObject({ grayscale: true, pauseResume: false, rotary: false });
    expect(jcz).toMatchObject({ grayscale: false, pauseResume: true, rotary: false });
    expect(machineCapabilities(makeMachineProfile(), 'grbl', runtime)).toMatchObject({
      grbl: true, pauseResume: true, rotary: true, depthMap: true, overscan: true, perforation: true,
    });
    expect(machineCapabilities(galvo).pauseResume).toBe(false);
    expect(machineCapabilities(makeMachineProfile(), 'grbl', { ...runtime, can_pause_resume: false }).pauseResume).toBe(false);
  });
});
