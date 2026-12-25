import { expect, it } from 'vitest';

type Locale = {
  panels: { machine: { preset: { catalog: Record<string, { description: string; advisory: string }> } } };
};

const locales = import.meta.glob<Locale>('../locales/*.json', { eager: true, import: 'default' });

it.each(Object.entries(locales))('keeps USB workspace and pump guidance in %s', (path, locale) => {
  const { usb_flatbed: basic, usb_flatbed_rear: rear, usb_flatbed_m7: pump } = locale.panels.machine.preset.catalog;
  const nano = locale.panels.machine.preset.catalog.k40_nano;
  expect(nano.description).toContain('M2/M3');
  expect(nano.advisory).toContain('{width} x {height}');
  expect(nano.advisory).not.toMatch(/GRBL|S1000|\$3[02]|baud/);
  const { laserpecker_slide: slide, k40_smoothie_front: front, k40_smoothie_rear: back } = locale.panels.machine.preset.catalog;
  for (const entry of [slide, front, back]) {
    expect(entry.advisory).toContain('{width} x {height}');
    expect(entry.advisory).toContain('{baud}');
    expect(entry.advisory).not.toMatch(/GRBL|\$3[02]/);
  }
  expect(slide.advisory).toContain('S{scale}');
  expect(slide.advisory).toContain('M3031');
  expect(front.advisory).not.toBe(back.advisory);
  expect(front.advisory).toContain('Smoothieware');
  expect(back.advisory).toContain('Smoothieware');
  const master = locale.panels.machine.preset.catalog.neje_master_2_usb;
  expect(master.advisory).toContain(basic.advisory);
  expect(master.advisory.slice(basic.advisory.length)).toContain('GRBL');
  // The lid warning comes first, ahead of the shared rear-left text.
  const lid = locale.panels.machine.preset.catalog.usb_flatbed_rear_lid;
  expect(lid.description).toBe(rear.description);
  expect(lid.advisory.endsWith(rear.advisory)).toBe(true);
  const warning = lid.advisory.slice(0, -rear.advisory.length).trim();
  expect(warning).not.toBe('');
  expect(warning).not.toMatch(/[–—{}]/);
  if (!path.endsWith('/en.json')) expect(warning).not.toContain('Opening the lid');
  for (const entry of [basic, rear, pump, master]) {
    expect(entry.description.trim()).not.toBe('');
    for (const setting of ['{width} x {height}', '$30', '$32=1']) {
      expect(entry.advisory).toContain(setting);
    }
  }
  expect(basic.advisory).toContain('S{scale}');
  expect(basic.advisory).toContain('{baud}');
  expect(rear.advisory).toContain('S1000');
  expect(pump.advisory).toContain('S1000');
  expect(rear.advisory).not.toMatch(/M[789]/);
  expect(basic.advisory).not.toMatch(/M[789]/);
  expect(pump.advisory).toContain('M7/M9');
});
