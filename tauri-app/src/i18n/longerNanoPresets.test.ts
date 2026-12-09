import { describe, expect, it } from 'vitest';
import { longerNanoPresetCases } from '../test-utils/longerNanoPresets';

type Locale = {
  panels: { machine: { preset: { catalog: Record<string, { description: string; advisory: string }> } } };
};
const locales = import.meta.glob<Locale>('../locales/*.json', { eager: true, import: 'default' });

describe('Longer Nano preset guidance', () => {
  it.each(Object.entries(locales))('keeps the Experimental label and setup facts in %s', (_path, locale) => {
    for (const { presetId } of longerNanoPresetCases) {
      const entry = locale.panels.machine.preset.catalog[presetId];
      expect(entry, presetId).toBeDefined();
      expect(entry.description, presetId).toMatch(/^Experimental\. \S/);
      for (const setting of ['100 x 100', 'S1000', '921600', 'M3', '$nano/work/mode=1']) {
        expect(entry.advisory, presetId).toContain(setting);
      }
      expect(entry.advisory, presetId).toMatch(/0[.,]06/);
      expect(entry.advisory, presetId).toMatch(/0[.,]09/);
      expect(`${entry.description}${entry.advisory}`, presetId).not.toMatch(/[–—]/);
    }
  });
});
