import { expect, it, vi } from 'vitest';
import { drawWobble } from '../drawWobble';

function context() {
  return {
    save: vi.fn(), restore: vi.fn(), beginPath: vi.fn(), lineTo: vi.fn(), moveTo: vi.fn(),
    stroke: vi.fn(), lineWidth: 1.5,
  } as unknown as CanvasRenderingContext2D;
}

const viewport = { canvasWidth: 500, canvasHeight: 300, zoom: 100, offset: { x: 5, y: 0 } };
const points = [{ x: 0, y: 0 }, { x: 10, y: 0 }];
const wobble = { radius: 0.1, per_loop: 8, count: 801, reflected: false, distance: 62 };

it('draws a broad stroke at low zoom and resolves reflected loops at high zoom', () => {
  const ctx = context();
  const line = vi.spyOn(ctx, 'lineTo');
  drawWobble(ctx, points, wobble, viewport);
  expect(line).toHaveBeenCalledTimes(1);
  line.mockClear();
  const vp = { ...viewport, zoom: 2000 };
  const head = drawWobble(ctx, points, { ...wobble, reflected: true }, vp, 2 / 800);
  expect(line).toHaveBeenCalledTimes(2);
  expect(head.x).toBeCloseTo(0.025);
  expect(head.y).toBeCloseTo(-0.1);
});

it('keeps the original phase when clipping a multi-million point path', () => {
  const ctx = context();
  const line = vi.spyOn(ctx, 'lineTo');
  const head = drawWobble(ctx, [points[0], { x: 10000, y: 0 }], { ...wobble, count: 8_000_001 },
    { ...viewport, zoom: 10000, offset: { x: 4000, y: 0 } });
  expect(line.mock.calls.length).toBeGreaterThan(100);
  expect(line.mock.calls.length).toBeLessThan(3000);
  expect(head.x).toBeCloseTo(10000.1);
});
