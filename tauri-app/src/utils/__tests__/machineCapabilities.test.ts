import { describe, expect, it } from 'vitest';
import { makeMachineProfile } from '../../test-utils/projectFixtures';
import { layerAirAssist } from '../airAssist';
import { machineCapabilities, presetSerialDriver } from '../machineCapabilities';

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
  it('resolves the profile only when the runtime cannot identify the model', () => {
    const generic = makeMachineProfile({
      firmware_type: ' ',
      connection_preference: {
        type: 'serial', port_name: 'test', baud_rate: 115200,
        controller_selection: { mode: 'generic_grbl_compatible' },
      },
    });
    for (const profile of [generic, ...['grbl', 'fluid-nc', 'GRBL-HAL'].map(firmware_type =>
      makeMachineProfile({ firmware_type }))]) {
      expect(machineCapabilities(profile, 'unknown')).toMatchObject({ grbl: true, depthMap: true });
      expect(layerAirAssist({ profiles: [profile], activeProfileId: profile.id,
        runtimeControllerModel: 'unknown', connectionPreview: false })).toBe('toggle');
      expect(machineCapabilities(profile, 'ruida')).toMatchObject({ grbl: false, depthMap: false });
    }
    expect(machineCapabilities(undefined, 'unknown').depthMap).toBe(false);
    expect(machineCapabilities(makeMachineProfile({ firmware_type: ' ' })).driver).toBeUndefined();
  });

  it('binds G-code dwell, layer power and A-axis controls to the current driver', () => {
    const profile = makeMachineProfile({ firmware_type: 'marlin', use_constant_power: false });
    expect(machineCapabilities(profile, 'grbl')).toMatchObject({
      gcodeFlavor: 'grbl', layerPowerMode: true, rotaryAxisA: false,
    });
    for (const model of ['marlin', 'snapmaker', 'smoothieware'] as const) {
      expect(machineCapabilities(profile, model)).toMatchObject({
        gcodeFlavor: model === 'smoothieware' ? 'smoothieware' : 'marlin',
        layerPowerMode: false, rotaryAxisA: model !== 'snapmaker',
      });
    }
  });

  it('uses the imported MOPA range and checks the encoded nanosecond period', () => {
    const source = { ...galvo.galvo!.sources[0], frequency_khz_max: 4000, g3_laser_mode: 3,
      pulse_widths_ns: [5, 249, 250, 251], g3_pen_pulses: { pulse_width_us: 1, mopa_width_ns: 5 } };
    const capabilities = machineCapabilities({ ...galvo, galvo: { ...galvo.galvo!, sources: [source] } });
    expect(capabilities.source()!.frequency_khz_max).toBe(4000);
    expect(capabilities.acceptsRecipe({ frequency_khz: 4000, pulse_width_ns: 5 })).toBe(true);
    expect(capabilities.acceptsRecipe({ frequency_khz: 4001, pulse_width_ns: 5 })).toBe(false);
    expect(capabilities.acceptsRecipe({ frequency_khz: 3900, pulse_width_ns: 249 })).toBe(true);
    expect(capabilities.acceptsRecipe({ frequency_khz: 3900, pulse_width_ns: 251 })).toBe(false);
    const fixed = { ...source, pulse_widths_ns: [], g3_pen_pulses: { pulse_width_us: 1, mopa_width_ns: 250 } };
    const inherited = machineCapabilities({ ...galvo, galvo: { ...galvo.galvo!, sources: [fixed] } });
    expect(inherited.acceptsRecipe({ frequency_khz: 4000 })).toBe(false);
    expect(inherited.acceptsRecipe({ frequency_khz: 2000 })).toBe(true);
  });

  it('advertises a fiber frequency that fits the pulse after converting back to a period', () => {
    const source = { ...galvo.galvo!.sources[0], frequency_khz_max: 1000,
      g3_pen_pulses: { pulse_width_us: 1.9, mopa_width_ns: 100 } };
    const capabilities = machineCapabilities({ ...galvo, galvo: { ...galvo.galvo!, sources: [source] } });
    const maximum = capabilities.source()!.frequency_khz_max!;
    expect(1000 / maximum).toBeGreaterThanOrEqual(1.9);
    expect(capabilities.acceptsRecipe({ frequency_khz: maximum })).toBe(true);
    expect(capabilities.acceptsRecipe({ frequency_khz: 1000 / 1.9 })).toBe(false);
    expect(source.frequency_khz_max).toBe(1000);
  });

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
    const offlineGalvo = machineCapabilities({ ...galvo, firmware_type: 'offline' }, null, null);
    expect(bsl).toMatchObject({ grayscale: true, pauseResume: true, rotary: true, galvoRotary: true });
    expect(jcz).toMatchObject({ dotMode: true, grayscale: true, pauseResume: true, rotary: true, galvoRotary: true });
    expect(offlineGalvo).toMatchObject({ galvo: true, rotary: false, galvoRotary: false });
    expect(machineCapabilities(makeMachineProfile(), 'grbl', runtime)).toMatchObject({
      grbl: true, pauseResume: true, rotary: true, galvoRotary: false, depthMap: true, overscan: true, perforation: true,
    });
    for (const model of ['marlin', 'snapmaker', 'smoothieware'] as const) {
      expect(machineCapabilities(makeMachineProfile({ firmware_type: model }))).toMatchObject({
        grbl: false, rotary: true, galvoRotary: false, depthMap: false, overscan: true, perforation: true,
      });
    }
    expect(machineCapabilities(galvo).pauseResume).toBe(false);
    expect(machineCapabilities(makeMachineProfile(), 'grbl', { ...runtime, can_pause_resume: false }).pauseResume).toBe(false);
  });

  it('recognizes xTool V2 galvo profiles without exposing BSL/JCZ-only timing or cylinder controls', () => {
    const f2Ultra = makeMachineProfile({
      firmware_type: 'xtool_v2',
      xtool_v2_model: 'f2_ultra',
      galvo: {
        ...galvo.galvo!,
        sources: [
          {
            id: 'fiber',
            name: 'MOPA fiber (red)',
            kind: 'fiber',
            max_power_percent: 100,
            frequency_khz_min: 1,
            frequency_khz_max: 4000,
            default_frequency_khz: 65,
            pulse_widths_ns: [200, 100, 50],
          },
          {
            id: 'diode',
            name: 'Blue diode',
            kind: 'diode',
            max_power_percent: 100,
            frequency_khz_min: 1,
            frequency_khz_max: 200,
            default_frequency_khz: 40,
            pulse_widths_ns: [],
          },
        ],
      },
    });
    const caps = machineCapabilities(f2Ultra, 'xtool_v2');
    expect(caps).toMatchObject({
      galvo: true,
      xtoolV2: true,
      bsl: false,
      jcz: false,
      galvoTiming: false,
      cylinderCorrection: false,
      rotary: false,
    });
    expect(caps.acceptsRecipe({ source_id: 'fiber', frequency_khz: 80, pulse_width_ns: 100 })).toBe(true);
    expect(caps.acceptsRecipe({ source_id: 'diode', frequency_khz: 40 })).toBe(true);
  });
});

it.each([
  ['k40_cohesion3d_mini', 'smoothieware', 'smoothieware'],
  ['laserpecker_lp5_slide_1064nm', 'laser_pecker', 'laser_pecker'],
  ['laserpecker_lp5_1064nm', 'grbl', 'laser_pecker'],
] as const)('prefers the adapter for %s until a controller connects', (presetId, firmware, driver) => {
  const profile = makeMachineProfile({
    preset_id: presetId, firmware_type: firmware,
    connection_preference: {
      type: 'serial', port_name: 'COM3', baud_rate: 115200,
      controller_selection: { mode: 'known_driver', driver: 'grbl' },
    },
  });
  expect(machineCapabilities(profile).driver).toBe(driver);
  expect(machineCapabilities(profile, 'grbl').driver).toBe('grbl');
});

it.each([
  ['laserpecker_lp5_slide_1064nm', 'laser_pecker'],
  ['laserpecker_lp4_450nm', 'grbl'],
  ['laserpecker_lx1', 'grbl'],
  ['laserpecker_lx1_max', 'grbl'],
  ['laserpecker_lx2', 'GRBL'],
] as const)('keeps generic rotary and depth controls off for the %s adapter', (preset_id, firmware_type) => {
  const profile = makeMachineProfile({ preset_id, firmware_type });
  expect(machineCapabilities(profile)).toMatchObject({
    driver: 'laser_pecker', gcodeFlavor: 'grbl', rotary: false, depthMap: false,
  });
  const saved = makeMachineProfile({
    preset_id, firmware_type,
    connection_preference: {
      type: 'network', host: 'test', port: 23, controller_selection: { mode: 'generic_grbl_compatible' },
    },
  });
  expect(machineCapabilities(saved)).toMatchObject(preset_id.startsWith('laserpecker_lx')
    ? { driver: 'grbl', rotary: true, depthMap: true }
    : { driver: 'laser_pecker', rotary: false, depthMap: false });
});

it('preserves a custom LaserPecker network profile without a serial preset', () => {
  const profile = makeMachineProfile({
    firmware_type: 'laser_pecker', preset_id: null,
    connection_preference: {
      type: 'network', host: '192.168.253.1', port: 8888,
      controller_selection: { mode: 'known_driver', driver: 'laser_pecker' },
    },
  });
  expect(presetSerialDriver(profile)).toBeUndefined();
  expect(machineCapabilities(profile).driver).toBe('laser_pecker');
});

it('gates genericGalvoZ strictly to JCZ and non-G3 BSL profiles when enabled and rotary is off', () => {
  const zOn = { enabled: true, steps_per_mm: 800, reverse: false, max_travel_mm: 20 };
  const jczOff = makeMachineProfile({ firmware_type: 'jcz', galvo: { ...galvo.galvo! } });
  const jczOn = makeMachineProfile({ firmware_type: 'jcz', galvo: { ...galvo.galvo!, z_axis: zOn } });
  const jczRotary = makeMachineProfile({ firmware_type: 'jcz', rotary_enabled: true, galvo: { ...galvo.galvo!, z_axis: zOn } });
  const otherBslOn = makeMachineProfile({ firmware_type: 'bsl', galvo: { ...galvo.galvo!, other_bsl_machine: true, z_axis: zOn } });
  const g3Profile = makeMachineProfile({
    firmware_type: 'bsl',
    galvo: {
      ...galvo.galvo!,
      other_bsl_machine: false,
      g3_z_axis_index: 1,
      g3_lift_half_mm_pulses: -3200,
      z_axis: zOn,
    },
  });

  expect(machineCapabilities(jczOff)).toMatchObject({ genericGalvoZProfile: true, genericGalvoZ: false, focusStep: false });
  expect(machineCapabilities(jczOn)).toMatchObject({ genericGalvoZProfile: true, genericGalvoZ: true, focusStep: true });
  expect(machineCapabilities(jczRotary)).toMatchObject({ dotMode: false, genericGalvoZProfile: true, genericGalvoZ: false, focusStep: false });
  const factory = { schema_version: 1, imported_at: '', provenance: [], unresolved: [] };
  for (const blocked of [
    { ...otherBslOn, preset_id: 'mecpow_x1_galvo' },
    { ...otherBslOn, galvo: { ...otherBslOn.galvo!, g3_import: factory } },
    { ...g3Profile, galvo: { ...g3Profile.galvo!, relative_lift_blocked: true } },
  ]) {
    expect(machineCapabilities(blocked)).toMatchObject({ genericGalvoZProfile: false, genericGalvoZ: false, focusStep: false });
  }
  expect(machineCapabilities(otherBslOn)).toMatchObject({ genericGalvoZProfile: true, genericGalvoZ: true, focusStep: true });
  expect(machineCapabilities(g3Profile)).toMatchObject({ genericGalvoZProfile: false, genericGalvoZ: false, focusStep: true });
});
