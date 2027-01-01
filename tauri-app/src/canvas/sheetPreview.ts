import type { PreviewData } from '../types/preview';
import type { Point2D } from '../types/project';

export type SheetMode = 'stacked' | 'upright' | 'bent';
export interface SheetOptions {
  mode: SheetMode;
  gap: number;
  bend: number;
  azimuth: number;
}
type Sheet = { index: number; outline: string; artwork: string; depth: number };
type Scene = { sheets: Sheet[]; viewBox: string } | 'sheet_limit' | 'no_vectors';

const MAX_SEGMENTS = 100_000;

// Orthographic view of the vector layers. Bend around a cylinder with the
// original sheet width as arc length. No changes to the execution plan.
export function projectSheets(
  data: PreviewData,
  { mode, gap, bend, azimuth }: SheetOptions,
): Scene {
  if (![gap, bend, azimuth].every(Number.isFinite) || Math.abs(bend) > 150) return 'no_vectors';
  let left = Infinity,
    right = -Infinity,
    top = Infinity,
    bottom = -Infinity;
  let count = 0;
  const indices: number[] = [];
  for (const [index, layer] of data.layers.entries()) {
    let visible = false;
    for (const path of layer.vector_paths) {
      count += Math.max(1, path.points.length);
      if (count > MAX_SEGMENTS) return 'sheet_limit';
      for (const p of path.points) {
        if (!Number.isFinite(p.x) || !Number.isFinite(p.y)) return 'no_vectors';
        visible = true;
        left = Math.min(left, p.x);
        right = Math.max(right, p.x);
        top = Math.min(top, p.y);
        bottom = Math.max(bottom, p.y);
      }
    }
    if (visible) indices.push(index);
    if (indices.length > 64) return 'sheet_limit';
  }
  if (!indices.length) return 'no_vectors';
  const cx = (left + right) / 2,
    cy = (top + bottom) / 2;
  const margin = Math.max(right - left, bottom - top, 1) * 0.04;
  left -= margin;
  right += margin;
  top -= margin;
  bottom += margin;
  const corners = [
    { x: left, y: top },
    { x: right, y: top },
    { x: right, y: bottom },
    { x: left, y: bottom },
  ];
  const theta = (azimuth * Math.PI) / 180;
  const cos = Math.cos(theta),
    sin = Math.sin(theta);
  const curvature = mode === 'bent' ? (bend * Math.PI) / 180 / (right - left) : 0;
  // Raise the view just above the steepest tangent facing the camera.
  // This keeps the cylindrical surface single-valued on screen so each
  // outline is simple and the sheet order stays valid across the field.
  const slope = Math.abs(sin) * Math.tan((Math.abs(curvature) * (right - left)) / 2);
  const elevation = Math.max(Math.asin(0.6), Math.atan(slope) + 0.06);
  const rise = Math.sin(elevation),
    lift = Math.cos(elevation);
  let minX = Infinity,
    minY = Infinity,
    maxX = -Infinity,
    maxY = -Infinity;
  const sheets: Sheet[] = [];
  let vertices = 0;
  for (const [position, index] of indices.entries()) {
    const offset = gap * (position - (indices.length - 1) / 2);
    const project = (x: number, y: number) => {
      const u = x - cx,
        v = y - cy;
      const angle = u * curvature;
      const a = curvature ? Math.sin(angle) / curvature : u;
      const b = mode === 'upright' ? offset : v;
      const z =
        mode === 'upright' ? -v : offset + (curvature ? (1 - Math.cos(angle)) / curvature : 0);
      const across = cos * a - sin * b;
      const away = sin * a + cos * b;
      const down = rise * away - lift * z;
      minX = Math.min(minX, across);
      maxX = Math.max(maxX, across);
      minY = Math.min(minY, down);
      maxY = Math.max(maxY, down);
      return across.toFixed(4) + ',' + down.toFixed(4);
    };
    const pathData = (points: Point2D[], closed: boolean) => {
      if (!points.length) return '';
      let d = 'M' + project(points[0].x, points[0].y);
      for (let i = 1; i < points.length + Number(closed); i++) {
        const a = points[i - 1],
          b = points[i % points.length];
        const steps = Math.max(1, Math.ceil(Math.abs((b.x - a.x) * curvature) * 12));
        vertices += steps;
        if (vertices > 2 * MAX_SEGMENTS) return null;
        for (let j = 1; j <= steps; j++) {
          d += 'L' + project(a.x + ((b.x - a.x) * j) / steps, a.y + ((b.y - a.y) * j) / steps);
        }
      }
      return d + (closed ? 'Z' : '');
    };
    const outline = pathData(corners, true);
    if (!outline) return 'sheet_limit';
    let artwork = '';
    for (const path of data.layers[index].vector_paths) {
      const d = pathData(path.points, path.closed);
      if (d === null) return 'sheet_limit';
      artwork += d;
    }
    sheets.push({ index, outline, artwork, depth: mode === 'upright' ? offset * cos : offset });
  }
  sheets.sort((a, b) => a.depth - b.depth);
  const pad = Math.max(maxX - minX, maxY - minY) * 0.05;
  return {
    sheets,
    viewBox: [minX - pad, minY - pad, maxX - minX + 2 * pad, maxY - minY + 2 * pad].join(' '),
  };
}
