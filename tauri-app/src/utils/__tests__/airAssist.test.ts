import { describe, expect, it } from 'vitest';
import { makeMachineProfile } from '../../test-utils/projectFixtures';
import { airAssistMode, layerAirAssist } from '../airAssist';
import type { MachineProfile } from '../../types/machine';

function state(overrides: Partial<MachineProfile> = {}) {
  const profile = makeMachineProfile(overrides);
  return { runtimeControllerModel: null, connectionPreview: false, profiles: [profile], activeProfileId: profile.id };
}

describe('Air Assist output', () => {
  it.each(['GRBL', 'fluid_nc', 'grblHAL', 'marlin', 'snapmaker', 'smoothieware'])(
    'retains legacy command defaults on %s profiles', (firmware_type) => {
      expect(layerAirAssist(state({ firmware_type }))).toBe('toggle');
    },
  );

  it.each(['bsl', 'jcz_galvo', 'lihuiyu', 'xtool_m1'])(
    'hides unused air commands on %s', (firmware_type) => {
      expect(airAssistMode(makeMachineProfile({ firmware_type }))).toBe('none');
    },
  );

  it.each(['trocen', 'topwisdom'])(
    'enables native air assist on %s offline DSP profiles', (firmware_type) => {
      const machine = state({ firmware_type, air_assist_on_gcode: '', air_assist_off_gcode: '' });
      expect(airAssistMode(machine.profiles[0])).toBe('native');
      expect(layerAirAssist(machine)).toBe('toggle');
    },
  );

  it('keeps blank commands editable but requires a pair for automatic air', () => {
    expect(layerAirAssist(state({ air_assist_on_gcode: '', air_assist_off_gcode: ' ' }))).toBe('hidden');
    for (const pair of [{ air_assist_on_gcode: ' ' }, { air_assist_off_gcode: '' }]) {
      const machine = state(pair);
      expect(airAssistMode(machine.profiles[0])).toBe('gcode');
      expect(layerAirAssist(machine)).toBe('clear');
    }
  });

  it('uses the connected controller over a saved choice and respects native Ruida air', () => {
    const machine = state({
      air_assist_on_gcode: '', air_assist_off_gcode: '',
      connection_preference: {
        type: 'network', host: 'machine.local', port: 50200,
        controller_selection: { mode: 'known_driver', driver: 'ruida' },
      },
    });
    expect(airAssistMode(machine.profiles[0])).toBe('native');
    expect(layerAirAssist(machine)).toBe('toggle');
    expect(layerAirAssist({ ...machine, runtimeControllerModel: 'lihuiyu_m2_nano' })).toBe('hidden');
  });
});
