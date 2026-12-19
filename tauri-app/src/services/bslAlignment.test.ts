import { expect, it } from 'vitest';
import { fitNinePoints } from './bslAlignment';

const lens = { work_area_mm: 100, offset_x_mm: 0.2, offset_y_mm: 0.1, rotation_deg: 0.3 };
const center = { x: 1, y: 2 };
const points = [-30,0,30].flatMap(x => [-30,0,30].map(y => [x,y]));
const rows = (angle = 0, shift = 0.3) => points.map(([x,y]) =>
  [x,y,x*Math.cos(angle)-y*Math.sin(angle)+shift, x*Math.sin(angle)+y*Math.cos(angle)-0.4].join(' ')).join('\n');

it('fits an inverse rotation around a nonzero scanner centre with prior offsets', () => {
  const a = Math.PI/180;
  const fit = fitNinePoints(rows(a), lens, center)!;
  expect(fit.allowed).toBe(true);
  expect(fit.max).toBeLessThan(1e-10);
  expect(fit.correction.rotation_deg).toBeCloseTo(-0.7);
  expect(fit.correction.offset_x_mm).toBeCloseTo(-0.8*Math.cos(a)+1.9*Math.sin(a)+0.7, 8);
  expect(fit.correction.offset_y_mm).toBeCloseTo(-0.8*Math.sin(a)-1.9*Math.cos(a)+2.4, 8);
});

it('accepts decimal commas and rejects incomplete, duplicated and implausible measurements', () => {
  expect(fitNinePoints(rows().replace(/\./g, ','), lens, center)?.correction.offset_y_mm).toBeCloseTo(0.5);
  expect(fitNinePoints(rows().split('\n').slice(1).join('\n'),lens,center)).toBeUndefined();
  expect(fitNinePoints(rows().replace('-30 -30 ', '0 0 '),lens,center)).toBeUndefined();
  expect(fitNinePoints(rows(0,4),lens,center)?.allowed).toBe(false);
  expect(fitNinePoints(rows().replace('-29.7', '-28.7'),lens,center)?.allowed).toBe(false);
});

it('accepts boundary targets whose measured marks shift slightly past the field edge', () => {
  const edge = [-50, 0, 50].flatMap(x => [-50, 0, 50].map(y => [x, y, x + 0.4, y - 0.3].join(' '))).join('\n');
  const fit = fitNinePoints(edge, { work_area_mm: 100, offset_x_mm: 0, offset_y_mm: 0, rotation_deg: 0 }, { x: 0, y: 0 });
  expect(fit?.allowed).toBe(true);
  expect(fit?.correction.offset_x_mm).toBeCloseTo(-0.4);
  expect(fit?.correction.offset_y_mm).toBeCloseTo(0.3);
});
