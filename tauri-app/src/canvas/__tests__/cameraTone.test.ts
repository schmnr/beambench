import { describe, expect, it } from 'vitest';
import {
  applyCameraTone,
  cameraToneTable,
  cameraToneValue,
  clampCameraTone,
  isNeutralCameraTone,
  NEUTRAL_CAMERA_TONE,
} from '../cameraTone';

describe('camera tone', () => {
  it('leaves the picture alone with both sliders at rest', () => {
    expect(isNeutralCameraTone(NEUTRAL_CAMERA_TONE)).toBe(true);
    for (const value of [0, 0.2, 0.5, 1]) {
      expect(cameraToneValue(value, NEUTRAL_CAMERA_TONE)).toBeCloseTo(value, 6);
    }
  });

  it('lifts dark parts with Shadows far more than light ones, and keeps white', () => {
    const tone = { exposure: 0, shadows: 1 };
    const dark = cameraToneValue(0.1, tone) - 0.1;
    const light = cameraToneValue(0.9, tone) - 0.9;
    expect(dark).toBeGreaterThan(0.3);
    expect(light).toBeLessThan(0.1);
    expect(cameraToneValue(1, tone)).toBe(1);
    expect(cameraToneValue(0, tone)).toBe(0);
  });

  it('brightens and darkens everything with Exposure and never leaves 0 to 1', () => {
    expect(cameraToneValue(0.2, { exposure: 0.5, shadows: 0 })).toBeCloseTo(0.4, 6);
    expect(cameraToneValue(0.4, { exposure: -0.5, shadows: 0 })).toBeCloseTo(0.2, 6);
    expect(cameraToneValue(0.9, { exposure: 1, shadows: 1 })).toBe(1);
  });

  it('gives a table that only ever rises', () => {
    const table = cameraToneTable({ exposure: 0.3, shadows: 0.6 });
    expect(table).toHaveLength(65);
    for (let index = 1; index < table.length; index += 1) {
      expect(table[index]).toBeGreaterThanOrEqual(table[index - 1]);
    }
  });

  it('keeps saved values in range and treats junk as rest', () => {
    expect(clampCameraTone({ exposure: 9, shadows: -3 })).toEqual({ exposure: 1, shadows: 0 });
    expect(clampCameraTone({ exposure: Number.NaN })).toEqual({ exposure: 0, shadows: 0 });
  });

  it('changes the colours of a drawn picture and leaves it see-through where it was', () => {
    const data = new Uint8ClampedArray([26, 26, 26, 128, 255, 255, 255, 255]);
    let written: Uint8ClampedArray | null = null;
    const context = {
      getImageData: () => ({ data }),
      putImageData: (pixels: { data: Uint8ClampedArray }) => { written = pixels.data; },
    } as unknown as CanvasRenderingContext2D;
    expect(applyCameraTone(context, 2, 1, { exposure: 0, shadows: 1 })).toBe(true);
    expect(written).not.toBeNull();
    expect(data[0]).toBeGreaterThan(100);
    expect(data[3]).toBe(128);
    expect(data[4]).toBe(255);
  });

  it('reports a picture whose pixels cannot be read', () => {
    const context = {
      getImageData: () => { throw new Error('tainted'); },
    } as unknown as CanvasRenderingContext2D;
    expect(applyCameraTone(context, 2, 1, { exposure: 0.5, shadows: 0 })).toBe(false);
  });
});
