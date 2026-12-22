import { describe, expect, it } from 'vitest';
import { barcodeRequest, drawBarcode } from '../drawObjects';
import type { ProjectObject } from '../../types/project';

const barcode = {
  id: 'code',
  bounds: { min: { x: 0, y: 0 }, max: { x: 50, y: 20 } },
  transform: { a: 1, b: 0, c: 0, d: 1, tx: 0, ty: 0 },
  data: {
    type: 'barcode', barcode_type: 'code128', data: 'A1', width: 50, height: 20, options: { show_text: true },
  },
} as unknown as ProjectObject & { data: Extract<ProjectObject['data'], { type: 'barcode' }> };

describe('barcode outline', () => {
  const draw = (filled: boolean) => {
    const calls: string[] = [];
    // Stands in for a canvas: records which drawing calls were made.
    const ctx = new Proxy({}, {
      get: (_target, name) => () => { calls.push(String(name)); },
      set: () => true,
    }) as CanvasRenderingContext2D;
    const cache = new Map([[barcodeRequest(barcode).cacheKey, 'M0,0 L50,0 L50,20 L0,20 Z']]);
    const viewport = { offset: { x: 0, y: 0 }, zoom: 1, canvasWidth: 400, canvasHeight: 300 };
    drawBarcode(ctx, barcode, '#000000', viewport, cache, filled);
    return calls.filter((call) => call === 'fill' || call === 'stroke');
  };

  it('fills without an outline, which would smudge the small number under the bars', () => {
    expect(draw(true)).toEqual(['fill']);
  });

  it('draws only the outline when artwork is not filled', () => {
    expect(draw(false)).toEqual(['stroke']);
  });
});
