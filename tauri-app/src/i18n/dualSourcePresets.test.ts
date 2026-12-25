import { describe, expect, it } from 'vitest';
import {
  machineSelectedSourcePresetCases,
  selectableSourcePresetCases,
  xtoolF1PresetCases,
} from '../test-utils/dualSourcePresets';

type Locale = {
  panels: { machine: { preset: { catalog: Record<string, { description: string; advisory: string }> } } };
};
const locales = import.meta.glob<Locale>('../locales/*.json', { eager: true, import: 'default' });

describe('guidance for machines with two laser sources', () => {
  it.each(Object.entries(locales))('names the laser each preset selects in %s', (_path, locale) => {
    const catalog = locale.panels.machine.preset.catalog;
    for (const { presetId, select, otherSelect, width, height, baud } of selectableSourcePresetCases) {
      const entry = catalog[presetId];
      expect(entry, presetId).toBeDefined();
      // Falcon T1C is Beta (matching longer_nano_6w); WeCreat Lumos remains Experimental.
      const expectedDescription = presetId.startsWith('wecreat_lumos_')
        ? catalog.longer_nano_duo_450nm.description
        : catalog.longer_nano_6w.description;
      expect(entry.description, presetId).toBe(expectedDescription);
      for (const setting of [`${width} x ${height}`, 'S1000', String(baud), select]) {
        expect(entry.advisory, presetId).toContain(setting);
      }
      expect(entry.advisory, presetId).not.toContain(otherSelect);
      expect(`${entry.description}${entry.advisory}`, presetId).not.toMatch(/[–—{}]/);
    }
    // Each infrared entry carries one extra sentence: the invisible beam warning.
    for (const [blue, infrared] of [
      ['creality_falcon_t1c_450nm', 'creality_falcon_t1c_1030nm'],
      ['wecreat_lumos_455nm', 'wecreat_lumos_1064nm'],
    ]) {
      expect(catalog[infrared].advisory.length, infrared).toBeGreaterThan(catalog[blue].advisory.length);
    }
  });

  it.each(Object.entries(locales))('describes the Lumos Flex like the Lumos, without its start commands, in %s', (_path, locale) => {
    const { wecreat_lumos: lumos, wecreat_lumos_flex: flex } = locale.panels.machine.preset.catalog;
    expect(flex).toBeDefined();
    expect(flex.description).toBe(lumos.description);
    for (const setting of ['116 x 116', 'S1000', '1000000', 'M18S1', 'M18S0', '455', '1064']) {
      expect(flex.advisory).toContain(setting);
    }
    expect(flex.advisory).not.toMatch(/M16|M57|M107|[–—{}]/);
  });

  it.each(Object.entries(locales))('gives the xTool F1 address and laser in %s', (_path, locale) => {
    const catalog = locale.panels.machine.preset.catalog;
    for (const { presetId, select, otherSelect, width, height } of xtoolF1PresetCases) {
      const entry = catalog[presetId];
      expect(entry, presetId).toBeDefined();
      expect(entry.description, presetId).toBe(catalog.longer_nano_duo_450nm.description);
      for (const setting of [`${width} x ${height}`, 'S1000', 'USB', '201.234.3.1', '8780', select]) {
        expect(entry.advisory, presetId).toContain(setting);
      }
      expect(entry.advisory, presetId).not.toContain(otherSelect);
      // No serial speed: this machine is not reached through a serial port.
      expect(entry.advisory, presetId).not.toContain('115200');
      expect(`${entry.description}${entry.advisory}`, presetId).not.toMatch(/[–—{}]/);
    }
    for (const [blue, infrared] of [
      ['xtool_f1_455nm', 'xtool_f1_1064nm'],
      ['xtool_f1_ultra_455nm', 'xtool_f1_ultra_1064nm'],
    ]) {
      expect(catalog[infrared].advisory.length, infrared).toBeGreaterThan(catalog[blue].advisory.length);
    }
  });

  it.each(Object.entries(locales))('says the laser is chosen on the machine in %s', (_path, locale) => {
    const catalog = locale.panels.machine.preset.catalog;
    for (const [presetId, base, size] of [
      ['atomstack_kraft_dual_20w_ir', 'atomstack_kraft_lite_40w', '500 x 320'],
      [machineSelectedSourcePresetCases[0].presetId, 'acmer_p2_10w', '400 x 390'],
    ]) {
      const entry = catalog[presetId];
      expect(entry, presetId).toBeDefined();
      expect(entry.description, presetId).toBe(catalog[base].description);
      expect(entry.advisory, presetId).toContain(size);
      expect(entry.advisory, presetId).toContain('Beam Bench');
      // Longer than the single-laser entry it builds on: four more sentences.
      expect(entry.advisory.length, presetId).toBeGreaterThan(catalog[base].advisory.length + 60);
      expect(`${entry.description}${entry.advisory}`, presetId).not.toMatch(/[–—{}]/);
    }
    expect(catalog.atomstack_kraft_dual_20w_ir.advisory).toContain('Laser mode');
  });
});
