import { readFileSync } from 'node:fs';
import { expect, it } from 'vitest';
import config from '../tailwind.config';

it('uses the bundled typeface with a system fallback', () => {
  const sans = (config.theme!.extend!.fontFamily as Record<string, string[]>).sans;
  expect(sans[0]).toBe('Geist Variable');
  expect(sans).toContain('system-ui');
});
it('never loads a font from the network', () => {
  for (const file of ['src/index.css', 'src/main.tsx', 'index.html']) {
    expect(readFileSync(file, 'utf8')).not.toMatch(/https?:\/\/[^"')\s]*font/i);
  }
});
