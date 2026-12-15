import { describe, expect, it, vi } from 'vitest';
import { cylinderBandEdgesMm, cylinderBandIsDrawable, cylinderBandSignature, drawCylinderBand } from './drawCylinderBand';
import { DARK_THEME } from './constants';
import { pxPerMm, type ViewportParams } from './ViewportTransform';
import type { Workspace } from '../types/project';

const workspace = { bed_width_mm: 110, bed_height_mm: 110, origin: 'top_left' } as Workspace;
const vp: ViewportParams = { offset: { x: 55, y: 55 }, zoom: 100, canvasWidth: 800, canvasHeight: 600 };
const scale = pxPerMm(100);
const screenX = (mm: number) => (mm - 55) * scale + 400;
const screenY = (mm: number) => (mm - 55) * scale + 300;

function context() {
  const calls: { method: string; args: unknown[] }[] = [];
  const record = (method: string) => vi.fn((...args: unknown[]) => { calls.push({ method, args }); });
  const ctx = {
    save: record('save'), restore: record('restore'), beginPath: record('beginPath'), moveTo: record('moveTo'),
    lineTo: record('lineTo'), stroke: record('stroke'), fillRect: record('fillRect'), fillText: record('fillText'),
    setLineDash: record('setLineDash'),
  } as unknown as CanvasRenderingContext2D;
  const of = (method: string) => calls.filter((call) => call.method === method).map((call) => call.args);
  return { ctx, of };
}

describe('the usable-width guide for cylinder correction', () => {
  it('draws nothing while the correction is off', () => {
    const { ctx, of } = context();
    drawCylinderBand(ctx, null, workspace, vp, DARK_THEME);
    drawCylinderBand(ctx, { axis: 'x', centreMm: 55, halfWidthMm: 0 }, workspace, vp, DARK_THEME);
    drawCylinderBand(ctx, { axis: 'x', centreMm: Number.NaN, halfWidthMm: 20 }, workspace, vp, DARK_THEME);
    expect(of('fillRect')).toEqual([]);
    expect(of('stroke')).toEqual([]);
    expect(cylinderBandIsDrawable(undefined)).toBe(false);
    expect(cylinderBandSignature(null)).toBe('none');
  });

  it('dims the work area outside the usable width and marks both limits and the centre', () => {
    const { ctx, of } = context();
    drawCylinderBand(ctx, { axis: 'x', centreMm: 55, halfWidthMm: 20, label: 'Usable width: 40.0 mm' }, workspace, vp,
      DARK_THEME);
    const close = (actual: unknown, expected: number) => expect(actual as number).toBeCloseTo(expected, 6);
    const strips = of('fillRect');
    expect(strips).toHaveLength(2);
    // Left of 35 mm and right of 75 mm, the full height of the work area.
    close(strips[0][0], screenX(0));
    close(strips[0][2], 35 * scale);
    close(strips[0][1], screenY(0));
    close(strips[0][3], 110 * scale);
    close(strips[1][0], screenX(75));
    close(strips[1][2], 35 * scale);
    const lines = of('moveTo').map((args) => args[0] as number);
    expect(lines).toHaveLength(3);
    close(lines[0], screenX(35));
    close(lines[1], screenX(75));
    close(lines[2], screenX(55));
    const [text, x, y] = of('fillText')[0];
    expect(text).toBe('Usable width: 40.0 mm');
    close(x, screenX(35) + 5);
    close(y, screenY(0) + 5);
    expect(of('save')).toHaveLength(1);
    expect(of('restore')).toHaveLength(1);
  });

  it('runs across the work area when the surface curves along Y', () => {
    const { ctx, of } = context();
    drawCylinderBand(ctx, { axis: 'y', centreMm: 55, halfWidthMm: 10 }, workspace, vp, DARK_THEME);
    const strips = of('fillRect');
    expect(strips[0][0] as number).toBeCloseTo(screenX(0), 6);
    expect(strips[0][1] as number).toBeCloseTo(screenY(0), 6);
    expect(strips[0][2] as number).toBeCloseTo(110 * scale, 6);
    expect(strips[0][3] as number).toBeCloseTo(45 * scale, 6);
    expect(of('moveTo')[0][1] as number).toBeCloseTo(screenY(45), 6);
    expect(of('fillText')).toEqual([]);
  });

  it('stays inside the work area when the object takes more than the lens can reach', () => {
    expect(cylinderBandEdgesMm({ axis: 'x', centreMm: 55, halfWidthMm: 80 }, workspace)).toEqual({ from: 0, to: 110, length: 110 });
    const { ctx, of } = context();
    drawCylinderBand(ctx, { axis: 'x', centreMm: 55, halfWidthMm: 80 }, workspace, vp, DARK_THEME);
    // Nothing to dim and no limit lines: only the centre line.
    expect(of('fillRect')).toEqual([]);
    expect(of('moveTo')).toHaveLength(1);
  });

  it('redraws the cached scene when the band changes', () => {
    const band = { axis: 'x' as const, centreMm: 55, halfWidthMm: 20, label: 'a' };
    expect(cylinderBandSignature(band)).not.toBe(cylinderBandSignature({ ...band, halfWidthMm: 21 }));
    expect(cylinderBandSignature(band)).not.toBe(cylinderBandSignature({ ...band, axis: 'y' }));
    expect(cylinderBandSignature(band)).toBe(cylinderBandSignature({ ...band }));
  });
});
