import { expect, it } from 'vitest';

type Locale = {
  panels: { machine: { preset: { catalog: Record<string, { description: string; advisory: string }> } } };
};

const locales = import.meta.glob<Locale>('../locales/*.json', { eager: true, import: 'default' });

it.each(Object.entries(locales))('keeps USB workspace and pump guidance in %s', (_path, locale) => {
  const { usb_flatbed: basic, usb_flatbed_m7: pump } = locale.panels.machine.preset.catalog;
  for (const entry of [basic, pump]) {
    expect(entry.description.trim()).not.toBe('');
    for (const setting of ['{width} x {height}', 'S1000', '$30', '$32=1']) {
      expect(entry.advisory).toContain(setting);
    }
  }
  expect(basic.advisory).not.toMatch(/M[789]/);
  expect(pump.advisory).toContain('M7/M9');
});
