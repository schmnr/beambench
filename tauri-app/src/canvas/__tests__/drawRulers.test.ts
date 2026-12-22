import { describe, it, expect, vi } from 'vitest';
import { computeRulerTicks, drawGrid, drawOrigin, drawRulers } from '../drawWorkspace';
import type { ViewportParams } from '../ViewportTransform';
import { DARK_THEME, RULER_SIZE } from '../constants';

const makeVp = (zoom: number): ViewportParams => ({
  zoom,
  offset: { x: 0, y: 0 },
  canvasWidth: 800,
  canvasHeight: 600,
});

describe('computeRulerTicks', () => {
  it('returns ticks at grid intervals for x axis', () => {
    const ticks = computeRulerTicks(10, 400, makeVp(100), 'x');
    expect(ticks.length).toBe(41); // 0 to 400 in steps of 10
    expect(ticks[0].label).toBe('0');
    expect(ticks[0].isMajor).toBe(true);
    expect(ticks[1].isMajor).toBe(false);
    expect(ticks[5].isMajor).toBe(true);
    expect(ticks[5].label).toBe('50');
  });

  it('spaces the ticks out when zoomed out, instead of dropping them', () => {
    // At zoom 20 a 10 mm step is 4 px, too tight to draw. 20 mm is 8 px.
    const ticks = computeRulerTicks(10, 400, makeVp(20), 'x');
    expect(ticks).toHaveLength(21);
    expect(ticks.filter((tick) => tick.isMajor).map((tick) => tick.label))
      .toEqual(['0', '100', '200', '300', '400']);
  });

  it.each([39, 20, 10, 5, 1])('keeps readable ruler ticks at zoom %d', (zoom) => {
    const ticks = computeRulerTicks(10, 3000, makeVp(zoom), 'x');
    expect(ticks.length).toBeGreaterThan(1);
    expect(ticks[1].screenPos - ticks[0].screenPos).toBeGreaterThanOrEqual(8);
    // Every tick still sits on one of the project's own grid lines.
    expect((ticks[1].screenPos - ticks[0].screenPos) / (2 * zoom / 100) / 10 % 1).toBeCloseTo(0, 6);
  });

  it('draws nothing for a grid spacing that is not a real size', () => {
    for (const spacing of [0, -5, Number.NaN]) {
      expect(computeRulerTicks(spacing, 400, makeVp(100), 'x')).toEqual([]);
    }
  });

  it('computes y axis ticks', () => {
    const ticks = computeRulerTicks(10, 400, makeVp(100), 'y');
    expect(ticks.length).toBe(41);
    expect(ticks[10].isMajor).toBe(true);
    expect(ticks[10].label).toBe('100');
  });

  it('counts a centered (galvo) ruler out from the middle of the field', () => {
    // 110 mm field, 10 mm grid: ticks at 5, 15, ... 105 mm from the edge
    // (this viewport draws 2 px per mm with world 0 at the canvas middle).
    const ticks = computeRulerTicks(10, 110, makeVp(100), 'x', 'mm', 'top_left', true);
    expect(ticks).toHaveLength(11);
    expect(ticks[0]).toMatchObject({ label: '-50', screenPos: 410, isMajor: true });
    expect(ticks[5]).toMatchObject({ label: '0', screenPos: 510, isMajor: true });
    expect(ticks[10]).toMatchObject({ label: '50', screenPos: 610, isMajor: true });
    expect(ticks[1]).toMatchObject({ label: '', isMajor: false });
  });

  it('counts a centered bottom-left Y ruler upward from the middle', () => {
    const ticks = computeRulerTicks(10, 110, makeVp(100), 'y', 'mm', 'bottom_left', true);
    const zero = ticks.find((tick) => tick.label === '0');
    const up = ticks.find((tick) => tick.label === '50');
    expect(zero?.screenPos).toBe(410);
    expect(up?.screenPos).toBe(310);
  });

  it('labels bottom-left Y rulers from the lower bed edge upward', () => {
    const ticks = computeRulerTicks(10, 100, makeVp(100), 'y', 'mm', 'bottom_left');
    expect(ticks[0]).toMatchObject({ label: '0', screenPos: 500, isMajor: true });
    expect(ticks[5]).toMatchObject({ label: '50', screenPos: 400, isMajor: true });
    expect(ticks[10]).toMatchObject({ label: '100', screenPos: 300, isMajor: true });
  });

  it('keeps X rulers unchanged for bottom-left workspaces', () => {
    const topLeftTicks = computeRulerTicks(10, 100, makeVp(100), 'x', 'mm', 'top_left');
    const bottomLeftTicks = computeRulerTicks(10, 100, makeVp(100), 'x', 'mm', 'bottom_left');
    expect(bottomLeftTicks).toEqual(topLeftTicks);
  });

  it('labels top-right X rulers from the right bed edge leftward and keeps Y top-down', () => {
    const xTicks = computeRulerTicks(10, 100, makeVp(100), 'x', 'mm', 'top_right');
    expect(xTicks[0]).toMatchObject({ label: '0', screenPos: 600, isMajor: true });
    expect(xTicks[5]).toMatchObject({ label: '50', screenPos: 500, isMajor: true });
    expect(xTicks[10]).toMatchObject({ label: '100', screenPos: 400, isMajor: true });

    const topLeftYTicks = computeRulerTicks(10, 100, makeVp(100), 'y', 'mm', 'top_left');
    const topRightYTicks = computeRulerTicks(10, 100, makeVp(100), 'y', 'mm', 'top_right');
    expect(topRightYTicks).toEqual(topLeftYTicks);
  });

  it('major ticks have labels, minor ticks do not', () => {
    const ticks = computeRulerTicks(10, 100, makeVp(100), 'x');
    const minors = ticks.filter((t) => !t.isMajor);
    const majors = ticks.filter((t) => t.isMajor);
    expect(minors.every((t) => t.label === '')).toBe(true);
    expect(majors.every((t) => t.label !== '')).toBe(true);
  });

  it('inch mode produces ticks at clean inch fractions', () => {
    // At zoom 100, 1/2" = 12.7mm → 25.4px screen, above MIN_INCH_GRID_SCREEN_PX
    const ticks = computeRulerTicks(10, 254, makeVp(100), 'x', 'inches');
    expect(ticks.length).toBeGreaterThan(0);
    // Major ticks should have clean inch labels (integer or short decimal)
    const majors = ticks.filter((t) => t.isMajor);
    expect(majors.length).toBeGreaterThan(0);
    for (const m of majors) {
      const inchVal = parseFloat(m.label);
      expect(Number.isFinite(inchVal)).toBe(true);
    }
  });

  const inchLines = (spacingInches: number, zoom: number) => {
    const ticks = computeRulerTicks(spacingInches * 25.4, 10 * 25.4, makeVp(zoom), 'x', 'inches');
    return {
      step: (ticks[1].screenPos - ticks[0].screenPos) / (2 * (zoom / 100)) / 25.4,
      labels: ticks.filter((tick) => tick.isMajor).map((tick) => tick.label),
    };
  };

  it('inch mode draws the chosen spacing and labels whole inches', () => {
    const whole = ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9', '10'];
    for (const spacing of [0.25, 0.5, 1]) {
      const { step, labels } = inchLines(spacing, 100);
      expect(step).toBeCloseTo(spacing, 6);
      expect(labels).toEqual(whole);
    }
  });

  it('inch mode thins a dense grid to steps that still land on whole inches', () => {
    // 0.1 in is 5 px at 100%, too close to draw; every second line is not.
    expect(inchLines(0.1, 100).step).toBeCloseTo(0.2, 6);
    expect(inchLines(0.1, 400).step).toBeCloseTo(0.1, 6);
    // 0.25 in is 1.3 px at 10%; five times that would be 1.25 in.
    const { step, labels } = inchLines(0.25, 10);
    expect(step).toBeCloseTo(2, 6);
    expect(labels).toEqual(['0', '10']);
  });
});

describe('drawOrigin', () => {
  function createMockCtx() {
    return {
      beginPath: vi.fn(),
      moveTo: vi.fn(),
      lineTo: vi.fn(),
      stroke: vi.fn(),
      strokeStyle: '',
      lineWidth: 1,
    } as unknown as CanvasRenderingContext2D;
  }

  it('draws the origin marker at the upper-left for top-left origin workspaces', () => {
    const ctx = createMockCtx();
    const vp = makeVp(100);

    drawOrigin(ctx, { bed_width_mm: 100, bed_height_mm: 100, origin: 'top_left' }, vp, DARK_THEME);

    expect(ctx.strokeStyle).toBe(DARK_THEME.originStroke);

    expect((ctx.moveTo as ReturnType<typeof vi.fn>).mock.calls[0]).toEqual([388, 300]);
    expect((ctx.lineTo as ReturnType<typeof vi.fn>).mock.calls[0]).toEqual([412, 300]);
    expect((ctx.moveTo as ReturnType<typeof vi.fn>).mock.calls[1]).toEqual([400, 288]);
    expect((ctx.lineTo as ReturnType<typeof vi.fn>).mock.calls[1]).toEqual([400, 312]);
  });

  it('draws the origin marker at the lower-left for bottom-left origin workspaces', () => {
    const ctx = createMockCtx();
    const vp = makeVp(100);

    drawOrigin(ctx, { bed_width_mm: 100, bed_height_mm: 100, origin: 'bottom_left' }, vp, DARK_THEME);

    expect((ctx.moveTo as ReturnType<typeof vi.fn>).mock.calls[0]).toEqual([388, 500]);
    expect((ctx.lineTo as ReturnType<typeof vi.fn>).mock.calls[0]).toEqual([412, 500]);
    expect((ctx.moveTo as ReturnType<typeof vi.fn>).mock.calls[1]).toEqual([400, 488]);
    expect((ctx.lineTo as ReturnType<typeof vi.fn>).mock.calls[1]).toEqual([400, 512]);
  });

  it('draws the origin marker at the upper-right for top-right origin workspaces', () => {
    const ctx = createMockCtx();
    const vp = makeVp(100);

    drawOrigin(ctx, { bed_width_mm: 100, bed_height_mm: 100, origin: 'top_right' }, vp, DARK_THEME);

    expect((ctx.moveTo as ReturnType<typeof vi.fn>).mock.calls[0]).toEqual([588, 300]);
    expect((ctx.lineTo as ReturnType<typeof vi.fn>).mock.calls[0]).toEqual([612, 300]);
    expect((ctx.moveTo as ReturnType<typeof vi.fn>).mock.calls[1]).toEqual([600, 288]);
    expect((ctx.lineTo as ReturnType<typeof vi.fn>).mock.calls[1]).toEqual([600, 312]);
  });
});

describe('drawRulers 4-sided', () => {
  function createMockCtx() {
    const fillRectCalls: { x: number; y: number; w: number; h: number }[] = [];
    return {
      ctx: {
        save: vi.fn(),
        restore: vi.fn(),
        fillRect: vi.fn((x: number, y: number, w: number, h: number) => fillRectCalls.push({ x, y, w, h })),
        beginPath: vi.fn(),
        moveTo: vi.fn(),
        lineTo: vi.fn(),
        stroke: vi.fn(),
        fillText: vi.fn(),
        translate: vi.fn(),
        rotate: vi.fn(),
        measureText: vi.fn(() => ({ width: 20 })),
        fillStyle: '',
        strokeStyle: '',
        lineWidth: 1,
        font: '',
        textBaseline: '',
        textAlign: '',
      } as unknown as CanvasRenderingContext2D,
      fillRectCalls,
    };
  }

  it('draws 4 ruler backgrounds and 4 corner squares', () => {
    const { ctx, fillRectCalls } = createMockCtx();
    const vp = makeVp(100);
    const workspace = { bed_width_mm: 400, bed_height_mm: 400, origin: 'top_left' };
    const R = RULER_SIZE;

    drawRulers(ctx, workspace as never, vp, 10, DARK_THEME);

    // Should have:
    // 1 corner square (top-left)
    // 1 top ruler bg
    // 1 left ruler bg
    // 1 bottom ruler bg
    // 1 right ruler bg
    // 3 corner squares (top-right, bottom-left, bottom-right)
    // = 8 total fillRect calls for backgrounds (plus tick label fillText calls go through fillText)

    // Filter for the ruler background rects (large enough to be ruler backgrounds)
    const bgRects = fillRectCalls.filter((r) =>
      (r.w >= R || r.h >= R) // at least one dimension should be >= RULER_SIZE
    );

    // Top-left corner: (0, 0, R, R)
    expect(bgRects.some((r) => r.x === 0 && r.y === 0 && r.w === R && r.h === R)).toBe(true);

    // Top ruler: (R, 0, canvasWidth-R, R)
    expect(bgRects.some((r) => r.x === R && r.y === 0 && r.w === vp.canvasWidth - R && r.h === R)).toBe(true);

    // Left ruler: (0, R, R, canvasHeight-R)
    expect(bgRects.some((r) => r.x === 0 && r.y === R && r.w === R && r.h === vp.canvasHeight - R)).toBe(true);

    // Bottom ruler: (R, canvasHeight-R, canvasWidth-R, R)
    expect(bgRects.some((r) => r.x === R && r.y === vp.canvasHeight - R && r.w === vp.canvasWidth - R && r.h === R)).toBe(true);

    // Right ruler: (canvasWidth-R, R, R, canvasHeight-R)
    expect(bgRects.some((r) => r.x === vp.canvasWidth - R && r.y === R && r.w === R && r.h === vp.canvasHeight - R)).toBe(true);

    // Top-right corner: (canvasWidth-R, 0, R, R)
    expect(bgRects.some((r) => r.x === vp.canvasWidth - R && r.y === 0 && r.w === R && r.h === R)).toBe(true);

    // Bottom-left corner: (0, canvasHeight-R, R, R)
    expect(bgRects.some((r) => r.x === 0 && r.y === vp.canvasHeight - R && r.w === R && r.h === R)).toBe(true);

    // Bottom-right corner: (canvasWidth-R, canvasHeight-R, R, R)
    expect(bgRects.some((r) => r.x === vp.canvasWidth - R && r.y === vp.canvasHeight - R && r.w === R && r.h === R)).toBe(true);
  });

  it('draws ticks on all 4 edges', () => {
    const { ctx } = createMockCtx();
    const vp = makeVp(100);
    const workspace = { bed_width_mm: 100, bed_height_mm: 100, origin: 'top_left' };

    drawRulers(ctx, workspace as never, vp, 10, DARK_THEME);

    // moveTo/lineTo should be called many times (4 edges * ticks per edge)
    const moveToCount = (ctx.moveTo as ReturnType<typeof vi.fn>).mock.calls.length;
    const lineToCount = (ctx.lineTo as ReturnType<typeof vi.fn>).mock.calls.length;

    // At zoom 100, 10mm spacing = 2px screen spacing, each edge ~11 ticks (0..100 step 10)
    // 4 edges * 11 ticks = 44 tick lines minimum
    expect(moveToCount).toBeGreaterThanOrEqual(40);
    expect(lineToCount).toBeGreaterThanOrEqual(40);
  });
});

describe('drawGrid', () => {
  const recordVerticalLines = (centered: boolean) => {
    const lines: Array<{ x: number; major: boolean }> = [];
    let style = '';
    const ctx = {
      save: vi.fn(), restore: vi.fn(), beginPath: vi.fn(), rect: vi.fn(), clip: vi.fn(), stroke: vi.fn(), lineTo: vi.fn(),
      set strokeStyle(value: string) { style = value; },
      get strokeStyle() { return style; },
      lineWidth: 0,
      moveTo: (x: number, y: number) => {
        // Vertical lines start at the bed top (screen y 300 for this viewport).
        if (y === 300) lines.push({ x, major: style === DARK_THEME.gridLineMajor });
      },
    } as unknown as CanvasRenderingContext2D;
    drawGrid(ctx, { bed_width_mm: 110, bed_height_mm: 110, origin: 'top_left' }, makeVp(100), 10, DARK_THEME, 'mm', centered);
    return lines;
  };

  it('draws a galvo grid out from the middle of the field, with a major line through it', () => {
    const lines = recordVerticalLines(true);
    // 2 px per mm, bed from screen x 400: lines at 5, 15, ... 105 mm.
    expect(lines.map((line) => line.x)).toEqual([410, 430, 450, 470, 490, 510, 530, 550, 570, 590, 610]);
    expect(lines.find((line) => line.x === 510)?.major).toBe(true);
  });

  it('keeps the corner grid for other machines', () => {
    const lines = recordVerticalLines(false);
    expect(lines[0].x).toBe(420);
    expect(lines[lines.length - 1].x).toBe(620);
  });
});

describe('drawGrid when zoomed out', () => {
  it('draws the same lines the ruler marks', () => {
    const verticals: number[] = [];
    const ctx = {
      save: vi.fn(), restore: vi.fn(), beginPath: vi.fn(), rect: vi.fn(), clip: vi.fn(), stroke: vi.fn(),
      moveTo: vi.fn((x: number, y: number) => { last = { x, y }; }),
      lineTo: vi.fn((x: number) => { if (x === last.x) verticals.push(x); }),
      strokeStyle: '',
      lineWidth: 1,
    } as unknown as CanvasRenderingContext2D;
    let last = { x: 0, y: 0 };
    const vp = makeVp(20);

    drawGrid(ctx, { bed_width_mm: 400, bed_height_mm: 400, origin: 'top_left' }, vp, 10, DARK_THEME);

    const ticks = computeRulerTicks(10, 400, vp, 'x').map((tick) => tick.screenPos);
    expect(verticals.length).toBeGreaterThan(0);
    // The ruler also marks the bed's own edge at 0.
    expect(verticals).toEqual(ticks.slice(1));
  });
});
