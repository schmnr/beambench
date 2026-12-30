import { expect, it } from 'vitest';
import { makeLayer } from '../test-utils/projectFixtures';
import { colorDefault, setColorDefault } from './colorDefaults';

it('scopes speed and power to a single machine, color and operation', () => {
  const entry = { ...makeLayer().entries[0], speed_mm_min: 520, power_percent: 21, power_min_percent: 4,
    gcode_prefix:'M3', z_offset_mm: 8, air_assist:true };
  setColorDefault('machine-1', '#AbCdEf', entry, false);
  expect(colorDefault('machine-1', '#abcdef', entry.operation)).toEqual({
    speed_mm_min: 520, power_percent: 21, power_min_percent: 4,
  });
  expect(colorDefault('machine-2', '#abcdef', entry.operation)).toBeUndefined();
  expect(colorDefault('machine-1', '#abcdef', 'tool')).toBeUndefined();
  setColorDefault('machine-1', '#abcdef', entry, true);
  expect(colorDefault('machine-1', '#abcdef', entry.operation)).toBeUndefined();
});
