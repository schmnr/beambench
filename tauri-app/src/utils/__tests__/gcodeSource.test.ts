import { describe, expect, it } from 'vitest';
import {
  activeProjectGcodeSources,
  defaultGcodeSource,
  formatGcodeSourceLabel,
  isMultiSourceGcodeProfile,
  resolveEntryGcodeSource,
  visibleFramingGcodeSource,
} from '../gcodeSource';
import { makeLayer, makeMachineProfile } from '../../test-utils/projectFixtures';
import type { GcodeLaserSource } from '../../types/machine';
import type { ProjectObject } from '../../types/project';

const BLUE_DIODE: GcodeLaserSource = {
  id: 'diode_450nm',
  name: '450 nm Blue Diode',
  wavelength_nm: 450,
  kind: 'diode',
  select_gcode: 'M500 D12',
  visible_for_framing: true,
};

const IR_1030: GcodeLaserSource = {
  id: 'ir_1030nm',
  name: '1030 nm Infrared',
  wavelength_nm: 1030,
  kind: 'infrared',
  select_gcode: 'M500 D11',
  visible_for_framing: false,
};

function makeDualProfile(sources: GcodeLaserSource[] = [BLUE_DIODE, IR_1030]) {
  return makeMachineProfile({ id: 'p-dual', gcode_sources: sources });
}

describe('gcodeSource helpers', () => {
  it('treats empty or single-source profiles as non-multi-source', () => {
    expect(isMultiSourceGcodeProfile(null)).toBe(false);
    expect(isMultiSourceGcodeProfile(makeMachineProfile())).toBe(false);
    expect(isMultiSourceGcodeProfile(makeDualProfile([BLUE_DIODE]))).toBe(false);
    expect(isMultiSourceGcodeProfile(makeDualProfile())).toBe(true);
  });

  it('prefers the visible framing source as the default even when listed second', () => {
    const profile = makeDualProfile([IR_1030, BLUE_DIODE]);
    expect(visibleFramingGcodeSource(profile)?.id).toBe('diode_450nm');
    expect(defaultGcodeSource(profile)?.id).toBe('diode_450nm');
  });

  it('resolves explicit, default, and unknown entry source IDs', () => {
    const profile = makeDualProfile();
    expect(resolveEntryGcodeSource(profile, null)).toEqual({
      source: BLUE_DIODE,
      isUnknown: false,
      isDefault: true,
    });
    expect(resolveEntryGcodeSource(profile, 'ir_1030nm')).toEqual({
      source: IR_1030,
      isUnknown: false,
      isDefault: false,
    });
    expect(resolveEntryGcodeSource(profile, 'missing_id')).toEqual({
      source: undefined,
      isUnknown: true,
      isDefault: false,
    });
  });

  it('formats labels without duplicating wavelength when already present', () => {
    expect(formatGcodeSourceLabel(BLUE_DIODE)).toBe('450 nm Blue Diode');
    expect(
      formatGcodeSourceLabel({ ...BLUE_DIODE, name: 'Blue Diode' }),
    ).toBe('Blue Diode (450 nm)');
  });

  it('summarizes active project sources, IR-only jobs, and unknown IDs', () => {
    const profile = makeDualProfile();
    const irLayer = makeLayer({ id: 'l-ir', enabled: true });
    irLayer.entries[0].gcode_source_id = 'ir_1030nm';
    const badLayer = makeLayer({ id: 'l-bad', enabled: true });
    badLayer.entries[0].gcode_source_id = 'bogus_src';
    const disabledLayer = makeLayer({ id: 'l-off', enabled: false });
    disabledLayer.entries[0].gcode_source_id = 'diode_450nm';

    const irOnlySummary = activeProjectGcodeSources(profile, [irLayer, disabledLayer]);
    expect(irOnlySummary.sources).toEqual([IR_1030]);
    expect(irOnlySummary.hasInvisible).toBe(true);
    expect(irOnlySummary.hasInvisibleOnly).toBe(true);
    expect(irOnlySummary.unknownSourceIds).toEqual([]);
    expect(irOnlySummary.visibleFramingSource).toEqual(BLUE_DIODE);

    const badSummary = activeProjectGcodeSources(profile, [irLayer, badLayer]);
    expect(badSummary.unknownSourceIds).toEqual(['bogus_src']);

    // Respects object layer visibility when objects are provided.
    const visibleObj = { id: 'o1', layer_id: 'l-ir', visible: true } as ProjectObject;
    const filteredSummary = activeProjectGcodeSources(profile, [irLayer, badLayer], [visibleObj]);
    expect(filteredSummary.unknownSourceIds).toEqual([]);
    expect(filteredSummary.sources).toEqual([IR_1030]);
  });
});
