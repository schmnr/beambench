import type { FieldCorrection } from './galvoFieldCalService';

export const terms = ['scale', 'skew', 'trapezoid', 'bulge'] as const;
export type AxisAdjustments = Record<(typeof terms)[number], number>;
export const zeroAxis: AxisAdjustments = { scale: 0, skew: 0, trapezoid: 0, bulge: 0 };

// At a fixed cross-axis position v, the command is affine in u. Its extrema
// are on the left or right edge. Check the vertex of each edge parabola too.
function fits({ scale, skew, trapezoid, bulge }: AxisAdjustments) {
  if (
    ![scale, skew, trapezoid, bulge].every(Number.isFinite) ||
    scale < -10 ||
    scale > 0 ||
    [skew, trapezoid, bulge].some((v) => Math.abs(v) > 5)
  )
    return false;
  return [-1, 1].every((side) => {
    const slope = trapezoid + side * skew;
    const vertex = bulge === 0 ? 0 : slope / (2 * bulge);
    return [-1, 1, vertex].every(
      (v) => Math.abs(v) > 1 || scale + slope * v + bulge * (1 - v * v) <= 1e-10,
    );
  });
}

// Same normalized monomial order as field_cal::FieldCorrection.
// The percentages are signed command adjustments, independent of vendor units.
export function manualCorrection(
  width: number,
  height: number,
  x: AxisAdjustments,
  y: AxisAdjustments,
): FieldCorrection | null {
  if (!Number.isFinite(width) || width <= 0 || width !== height || !fits(x) || !fits(y))
    return null;
  const half = width / 2;
  const mm = (percent: number) => (percent * half) / 100;
  return {
    on: true,
    hx: half,
    hy: half,
    px: [0, mm(100 + x.scale + x.bulge), mm(x.skew), 0, mm(x.trapezoid), 0, 0, 0, mm(-x.bulge), 0],
    py: [0, mm(y.skew), mm(100 + y.scale + y.bulge), 0, mm(y.trapezoid), 0, 0, mm(-y.bulge), 0, 0],
    gx: [],
    gy: [],
    n: 0,
    dots: 0,
    date: '',
    basis: 'manual',
    beforeMaxMm: 0,
    beforeRmsMm: 0,
    afterMaxMm: 0,
    afterRmsMm: 0,
    scaleXPct: 0,
    scaleYPct: 0,
  };
}

export function gridLines(x: AxisAdjustments, y: AxisAdjustments) {
  const axis = (u: number, v: number, a: AxisAdjustments) =>
    u * (100 + a.scale + a.bulge * (1 - v * v) + a.trapezoid * v) + a.skew * v;
  return Array.from({ length: 18 }, (_, i) => {
    const fixed = (i % 9) / 4 - 1;
    return Array.from({ length: 25 }, (_, j) => {
      const moving = j / 12 - 1;
      const [u, v] = i < 9 ? [fixed, moving] : [moving, fixed];
      return [axis(u, v, x), -axis(v, u, y)].join(',');
    }).join(' ');
  });
}
