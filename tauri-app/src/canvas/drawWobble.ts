import type { Point2D } from '../types/project';
import type { WobblePreview } from '../types/preview';
import { pxPerMm, worldToScreen, type ViewportParams } from './ViewportTransform';

const lengths = new WeakMap<Point2D[], Float64Array>();

function distances(points: Point2D[]) {
  const cached = lengths.get(points);
  if (cached) return cached;
  const result = new Float64Array(points.length);
  for (let i = 1; i < points.length; i++) {
    result[i] = result[i - 1] + Math.hypot(points[i].x - points[i - 1].x, points[i].y - points[i - 1].y);
  }
  lengths.set(points, result);
  return result;
}

// Clip the centre line against the viewport expanded by one radius.
// Include adjoining samples so a chord crossing the edge is never lost.
function visibleRange(a: Point2D, b: Point2D, vp: ViewportParams, pad: number) {
  let start = 0;
  let end = 1;
  for (const axis of ['x', 'y'] as const) {
    const max = (axis === 'x' ? vp.canvasWidth : vp.canvasHeight) + pad;
    const delta = b[axis] - a[axis];
    if (!delta) {
      if (a[axis] < -pad || a[axis] > max) return null;
      continue;
    }
    const lo = (-pad - a[axis]) / delta;
    const hi = (max - a[axis]) / delta;
    start = Math.max(start, Math.min(lo, hi));
    end = Math.min(end, Math.max(lo, hi));
    if (start > end) return null;
  }
  return { start, end };
}

/** Sample only the visible intervals, preserving the original loop phase. */
export function drawWobble(
  ctx: CanvasRenderingContext2D, points: Point2D[], wobble: WobblePreview,
  vp: ViewportParams, fraction = 1,
): Point2D {
  const cumulative = distances(points);
  const length = cumulative[cumulative.length - 1];
  const steps = wobble.count - 1;
  const last = Math.floor(steps * Math.min(1, Math.max(0, fraction)));
  const scale = pxPerMm(vp.zoom);
  const radius = wobble.radius * scale;
  const pitch = scale * length * wobble.per_loop / steps;
  const sample = (index: number, circle: boolean) => {
    const d = length * index / steps;
    let lo = 0;
    let hi = points.length - 1;
    while (hi - lo > 1) {
      const mid = (lo + hi) >>> 1;
      if (cumulative[mid] < d) lo = mid;
      else hi = mid;
    }
    const t = (d - cumulative[lo]) / (cumulative[hi] - cumulative[lo] || 1);
    const angle = 2 * Math.PI * (index % wobble.per_loop) / wobble.per_loop;
    const r = circle ? wobble.radius : 0;
    return {
      x: points[lo].x + t * (points[hi].x - points[lo].x) + r * Math.cos(angle),
      y: points[lo].y + t * (points[hi].y - points[lo].y) + r * Math.sin(angle) * (wobble.reflected ? -1 : 1),
    };
  };
  const ranges: [number, number][] = [];
  let detail = radius >= 2 && pitch >= 0.75;
  let remaining = 100_000;
  for (let i = 1; detail && i < points.length; i++) {
    const a = worldToScreen(points[i - 1], vp);
    const b = worldToScreen(points[i], vp);
    const clip = visibleRange(a, b, vp, radius + 2);
    if (!clip) continue;
    const index = (t: number) => (cumulative[i - 1] + (cumulative[i] - cumulative[i - 1]) * t) * steps / length;
    const start = Math.floor(index(clip.start));
    const end = Math.min(last, Math.ceil(index(clip.end)));
    if (start > end) break;
    const previous = ranges[ranges.length - 1];
    if (previous && previous[1] >= start) previous[1] = end;
    else ranges.push([start, end]);
    remaining -= end - start + 1;
    detail = remaining >= 0;
  }
  ctx.save();
  ctx.beginPath();
  if (detail) {
    for (const [start, end] of ranges) {
      for (let i = start; i <= end; i++) {
        const p = worldToScreen(sample(i, true), vp);
        if (i === start) ctx.moveTo(p.x, p.y);
        else ctx.lineTo(p.x, p.y);
      }
    }
  } else {
    ctx.lineCap = 'round';
    ctx.lineJoin = 'round';
    ctx.lineWidth = Math.max(ctx.lineWidth, 2 * radius);
    const first = worldToScreen(points[0], vp);
    ctx.moveTo(first.x, first.y);
    for (let i = 1; i < points.length && cumulative[i] < length * last / steps; i++) {
      const p = worldToScreen(points[i], vp);
      ctx.lineTo(p.x, p.y);
    }
    const end = worldToScreen(sample(last, false), vp);
    ctx.lineTo(end.x, end.y);
  }
  ctx.stroke();
  ctx.restore();
  return sample(last, true);
}
