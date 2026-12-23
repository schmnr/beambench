import { readFileSync } from 'node:fs';
import { expect, it } from 'vitest';

it('keeps released feature guidance consistent with the controller matrix', () => {
  const guide = readFileSync('../docs/controller-compatibility.md', 'utf8');
  const row = (name: string) => guide.split('\n').find((line) => line.startsWith('| ' + name));
  expect(row('JCZ LMC')).toMatch(/grayscale/i);
  expect(row('JCZ LMC')).not.toMatch(/no grayscale/i);
  expect(guide).not.toMatch(/Grayscale images, perforation and offset fills are unavailable/i);
  expect(row('TopWisdom')).toContain('Beta Offline Export');
  expect(row('HPGL')).toContain('Experimental Offline Export');
  const ruida = guide.split('### Ruida Notes')[1].split('###')[0];
  expect(ruida).toContain('Start From Current Position');
  expect(ruida).toMatch(/verified writes/i);
  expect(ruida).toMatch(/turn rotary mode off/);
});
