import type { BslAlignment } from '../types/machine';

type Point = { x: number; y: number };
const radians = Math.PI / 180;
function rotate(x: number, y: number, angle: number): Point {
  return { x: x * Math.cos(angle) - y * Math.sin(angle), y: x * Math.sin(angle) + y * Math.cos(angle) };
}

export function isAlignmentWithinLimits(lens: BslAlignment, candidate: BslAlignment): boolean {
  return [candidate.offset_x_mm, candidate.offset_y_mm, candidate.rotation_deg].every(Number.isFinite) &&
    Math.hypot(candidate.offset_x_mm - lens.offset_x_mm, candidate.offset_y_mm - lens.offset_y_mm) <= 2 &&
    Math.abs(candidate.rotation_deg - lens.rotation_deg) <= 2;
}

// Rows are target X Y and observed X Y in the same centred scanner frame.
// Estimate an orientation-preserving rigid pose. Do not fit scale or distort the lens grid.
export function fitNinePoints(text: string, lens: BslAlignment & { work_area_mm: number }, center: Point) {
  const rows = text.trim().split(/\r?\n/).map(line => line.trim().split(/\s+/).map(token =>
    /^[+-]?(?:\d+(?:[.,]\d*)?|[.,]\d+)$/.test(token) ? Number(token.replace(',', '.')) : NaN));
  const half = lens.work_area_mm / 2;
  const observedLimit = half + 2;
  if (rows.length !== 9 || rows.some(r =>
    r.length !== 4 ||
    r.some(v => !Number.isFinite(v)) ||
    Math.abs(r[0]) > half || Math.abs(r[1]) > half ||
    Math.abs(r[2]) > observedLimit || Math.abs(r[3]) > observedLimit
  )) return;
  const xs = new Set(rows.map(r => r[0]));
  const ys = new Set(rows.map(r => r[1]));
  if (xs.size !== 3 || ys.size !== 3 || new Set(rows.map(([x,y]) => [x,y].join('/'))).size !== 9) return;
  const [tx, ty, mx, my] = [0,1,2,3].map(i => rows.reduce((sum, r) => sum + r[i], 0) / 9);
  let dot = 0, cross = 0;
  for (const [x,y,u,v] of rows) {
    dot += (x-tx)*(u-mx) + (y-ty)*(v-my);
    cross += (x-tx)*(v-my) - (y-ty)*(u-mx);
  }
  if (dot <= 0) return;
  const angle = Math.atan2(cross, dot);
  const errors = rows.map(([x,y,u,v]) => {
    const p = rotate(x-tx, y-ty, angle);
    return Math.hypot(p.x+mx-u, p.y+my-v);
  });
  // Precompose the original map with the inverse measured pose. The native
  // scanner adds its offset BEFORE rotating about the configured centre.
  const p = rotate(tx + lens.offset_x_mm - center.x, ty + lens.offset_y_mm - center.y, angle);
  const correction = {
    offset_x_mm: p.x + center.x - mx,
    offset_y_mm: p.y + center.y - my,
    rotation_deg: lens.rotation_deg - angle / radians,
  };
  const rms = Math.sqrt(errors.reduce((sum,e) => sum + e*e, 0) / 9);
  const max = Math.max(...errors);
  const allowed = Math.abs(angle) <= 2*radians && max <= 0.1 &&
    Math.hypot(correction.offset_x_mm-lens.offset_x_mm, correction.offset_y_mm-lens.offset_y_mm) <= 2;
  return { correction, rms, max, allowed };
}
