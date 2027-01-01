import { describe, expect, it } from 'vitest';
import { gridLines, manualCorrection, zeroAxis } from '../manualFieldCorrection';

describe('manual galvo grid', () => {
  it('matches the exported cubic commands at every preview node', () => {
    const x = { scale: -6, skew: 1, trapezoid: -2, bulge: 3 };
    const y = { scale: -4, skew: -1, trapezoid: 1, bulge: -2 };
    const { px, py } = manualCorrection(150, 150, x, y)!;
    const grid = gridLines(x, y);
    expect(grid).toHaveLength(18);
    grid.forEach((line, i) => {
      line.split(' ').forEach((pair, j) => {
        const u = i < 9 ? i / 4 - 1 : j / 12 - 1;
        const v = i < 9 ? j / 12 - 1 : (i - 9) / 4 - 1;
        const m = [1, u, v, u * u, u * v, v * v, u ** 3, u * u * v, u * v * v, v ** 3];
        const apply = (p: number[]) => p.reduce((n, a, k) => n + a * m[k], 0);
        const [sx, sy] = pair.split(',').map(Number);
        expect(apply(px)).toBeCloseTo(sx * 0.75);
        expect(apply(py)).toBeCloseTo(-sy * 0.75);
      });
    });
  });
  it('rejects clipping at interior extrema, invalid ranges and non-square fields', () => {
    for (const change of [
      { scale: -4, bulge: 4, skew: 1 },
      { scale: 1 },
      { scale: -11 },
      { skew: NaN },
      { bulge: -6 },
    ]) {
      expect(manualCorrection(70, 70, zeroAxis, { ...zeroAxis, ...change })).toBeNull();
      expect(manualCorrection(70, 70, { ...zeroAxis, ...change }, zeroAxis)).toBeNull();
    }
    expect(manualCorrection(70, 150, zeroAxis, zeroAxis)).toBeNull();
    expect(manualCorrection(70, 70, zeroAxis, zeroAxis)?.px[1]).toBe(35);
  });
});
