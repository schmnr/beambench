import { describe, expect, it } from 'vitest';
import { longerNanoDuoPresetCases, longerNanoPresetCases } from '../test-utils/longerNanoPresets';

type Locale = {
  panels: { machine: { preset: { catalog: Record<string, { description: string; advisory: string }> } } };
};
const locales = import.meta.glob<Locale>('../locales/*.json', { eager: true, import: 'default' });

describe('Longer Nano preset guidance', () => {
  it.each(Object.entries(locales))('keeps the Beta description and setup facts in %s', (_path, locale) => {
    for (const { presetId } of longerNanoPresetCases) {
      const entry = locale.panels.machine.preset.catalog[presetId];
      expect(entry, presetId).toBeDefined();
      expect(entry.description, presetId).not.toMatch(/^Experimental\./);
      expect(entry.description.trim().length, presetId).toBeGreaterThan(0);
      for (const setting of ['100 x 100', 'S1000', '921600', 'M3', '$nano/work/mode=1']) {
        expect(entry.advisory, presetId).toContain(setting);
      }
      expect(entry.advisory, presetId).toMatch(/0[.,]06/);
      expect(entry.advisory, presetId).toMatch(/0[.,]09/);
      expect(`${entry.description}${entry.advisory}`, presetId).not.toMatch(/[–—]/);
    }
  });

  it.each(Object.entries(locales))('names the selected laser and the eye protection for the Nano Duo in %s', (_path, locale) => {
    const catalog = locale.panels.machine.preset.catalog;
    for (const { presetId, laserType, otherLaserType } of longerNanoDuoPresetCases) {
      const entry = catalog[presetId];
      expect(entry, presetId).toBeDefined();
      expect(entry.description, presetId).toMatch(/^Experimental\. \S/);
      expect(entry.description, presetId).toBe(`Experimental. ${catalog.longer_nano_6w.description}`);
      for (const setting of ['160 x 140', 'S1000', '921600', 'M3', '$nano/work/mode=1', `$nano/laser/type=${laserType}`, '450', '1064']) {
        expect(entry.advisory, presetId).toContain(setting);
      }
      expect(entry.advisory, presetId).not.toContain(`type=${otherLaserType}`);
      expect(`${entry.description}${entry.advisory}`, presetId).not.toMatch(/[–—{}]/);
    }
    // The infrared entry carries one extra sentence: the invisible beam warning.
    expect(catalog.longer_nano_duo_1064nm.advisory.length).toBeGreaterThan(catalog.longer_nano_duo_450nm.advisory.length);
  });
});
