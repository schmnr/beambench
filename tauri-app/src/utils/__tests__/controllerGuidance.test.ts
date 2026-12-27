import { readFileSync } from 'node:fs';
import { expect, it } from 'vitest';

it('keeps released feature guidance consistent with the controller matrix', () => {
  const guide = readFileSync('../docs/controller-compatibility.md', 'utf8');
  const row = (name: string) => guide.split('\n').find((line) => line.startsWith('| ' + name));
  expect(row('JCZ LMC')).toContain('| Beta |');
  expect(row('xTool D1')).toMatch(/1064 nm IR.*crosshair/);
  expect(row('xTool S1')).toMatch(/2W IR.*470 x 305/);
  for (const machine of ['Creality Falcon T1C', 'WeCreat Lumos']) {
    expect(row(machine)).toContain('per layer');
  }
  expect(guide).toContain('A-axis mapping requires grblHAL');
  expect(guide).toContain('`xtool-v2` (28900)');
  expect(guide).toContain('`aliencell-wifi` (6688)');
  expect(row('JCZ LMC')).toMatch(/grayscale/i);
  expect(row('JCZ LMC')).not.toMatch(/no grayscale/i);
  expect(guide).not.toMatch(/Grayscale images, perforation and offset fills are unavailable/i);
  expect(row('TopWisdom (`.out`)')).toContain('Beta Offline Export');
  expect(row('TopWisdom work area')).toMatch(/Experimental.*Read-only snapshot/);
  expect(row('HPGL')).toContain('Experimental Offline Export');
  const ruida = guide.split('### Ruida Notes')[1].split('###')[0];
  expect(ruida).toContain('Start From Current Position');
  expect(ruida).toMatch(/verified writes/i);
  expect(ruida).toMatch(/turn rotary mode off/);
});
