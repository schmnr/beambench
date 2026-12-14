import type { Workspace } from '../types/project';
import type { ViewportParams } from './ViewportTransform';
import { worldToScreen, worldToScreenDist } from './ViewportTransform';
import type { CanvasTheme } from './constants';
import {
  BED_LINE_WIDTH,
  MAJOR_GRID_INTERVAL,
  MIN_GRID_SCREEN_PX,
  MIN_INCH_GRID_SCREEN_PX,
  ORIGIN_SIZE,
  ORIGIN_LINE_WIDTH,
  RULER_FONT,
  RULER_SIZE,
} from './constants';

const MM_PER_INCH = 25.4;

/**
 * Choose an inch-based tick spacing (in mm) that looks reasonable at the
 * current zoom.  We try common fractions-of-an-inch: 1/16, 1/8, 1/4, 1/2,
 * 1, 2, 4, 6, 12 inches, and pick the smallest whose screen distance ≥
 * MIN_INCH_GRID_SCREEN_PX (higher than the mm threshold so lines are clearly
 * visible).  Grid drawing, ruler ticks, and snap all share this function so
 * they stay aligned.
 */
const INCH_INTERVALS_IN = [1/16, 1/8, 1/4, 1/2, 1, 2, 4, 6, 12];
const INCH_MAJOR_EVERY: Record<number, number> = {
  [1/16]: 16, [1/8]: 8, [1/4]: 4, [1/2]: 2,
  1: 1, 2: 6, 4: 3, 6: 2, 12: 1,
};

export function chooseInchInterval(zoom: number): { spacingMm: number; majorEvery: number } {
  for (const inches of INCH_INTERVALS_IN) {
    const mm = inches * MM_PER_INCH;
    if (worldToScreenDist(mm, zoom) >= MIN_INCH_GRID_SCREEN_PX) {
      return { spacingMm: mm, majorEvery: INCH_MAJOR_EVERY[inches] ?? MAJOR_GRID_INTERVAL };
    }
  }
  // Fallback: largest interval
  const last = INCH_INTERVALS_IN[INCH_INTERVALS_IN.length - 1];
  return { spacingMm: last * MM_PER_INCH, majorEvery: 1 };
}

/** Device pixels per CSS pixel of the current transform (1 when unknown). */
function canvasPixelScale(ctx: CanvasRenderingContext2D): number {
  if (typeof ctx.getTransform !== 'function') return 1;
  const transform = ctx.getTransform();
  if (!transform) return 1;
  const scale = Math.hypot(transform.a, transform.b);
  return Number.isFinite(scale) && scale > 0 ? scale : 1;
}

function resetShadow(ctx: CanvasRenderingContext2D): void {
  ctx.shadowColor = 'transparent';
  ctx.shadowBlur = 0;
  ctx.shadowOffsetX = 0;
  ctx.shadowOffsetY = 0;
}

export function drawBed(
  ctx: CanvasRenderingContext2D,
  workspace: Workspace,
  vp: ViewportParams,
  theme: CanvasTheme,
): void {
  const topLeft = worldToScreen({ x: 0, y: 0 }, vp);
  const bedW = worldToScreenDist(workspace.bed_width_mm, vp.zoom);
  const bedH = worldToScreenDist(workspace.bed_height_mm, vp.zoom);

  // Soft drop shadow under the bed fill only. Shadow sizes ignore the canvas
  // transform, so scale them by the device pixel ratio the surface applies.
  const pixelScale = canvasPixelScale(ctx);
  ctx.shadowColor = theme.bedShadowColor;
  ctx.shadowBlur = theme.bedShadowBlur * pixelScale;
  ctx.shadowOffsetX = 0;
  ctx.shadowOffsetY = theme.bedShadowOffsetY * pixelScale;
  ctx.fillStyle = theme.bedFill;
  ctx.fillRect(topLeft.x, topLeft.y, bedW, bedH);
  // Reset before anything else draws: a lingering shadow would blur every
  // grid line and object after it.
  resetShadow(ctx);

  ctx.strokeStyle = theme.bedStroke;
  ctx.lineWidth = BED_LINE_WIDTH;
  ctx.strokeRect(topLeft.x, topLeft.y, bedW, bedH);
}

/**
 * Grid line steps along one bed axis, inside the bed and past its first edge.
 * Steps count from the corner, or from the middle when centered. Step 0 is a
 * major line.
 */
function gridLineSteps(axisLengthMm: number, spacing: number, centered: boolean): number[] {
  const steps: number[] = [];
  const start = centered ? Math.ceil(-axisLengthMm / 2 / spacing) : 1;
  const end = centered ? Math.floor(axisLengthMm / 2 / spacing) : Math.floor(axisLengthMm / spacing);
  for (let i = start; i <= end; i++) {
    if (gridLineOffset(axisLengthMm, spacing, i, centered) <= 0) continue;
    steps.push(i);
  }
  return steps;
}

function gridLineOffset(axisLengthMm: number, spacing: number, step: number, centered: boolean): number {
  return (centered ? axisLengthMm / 2 : 0) + step * spacing;
}

export function drawGrid(
  ctx: CanvasRenderingContext2D,
  workspace: Workspace,
  vp: ViewportParams,
  gridSpacingMm: number,
  theme: CanvasTheme,
  displayUnit: 'mm' | 'inches' = 'mm',
  centered = false,
): void {
  // In inch mode, use inch-based intervals that match the ruler ticks
  let spacing: number;
  let majorEvery: number;
  if (displayUnit === 'inches') {
    const chosen = chooseInchInterval(vp.zoom);
    spacing = chosen.spacingMm;
    majorEvery = chosen.majorEvery;
  } else {
    spacing = gridSpacingMm;
    majorEvery = MAJOR_GRID_INTERVAL;
  }

  const screenSpacing = worldToScreenDist(spacing, vp.zoom);

  // Don't draw if lines would be too close together
  if (screenSpacing < MIN_GRID_SCREEN_PX) return;

  const bedTopLeft = worldToScreen({ x: 0, y: 0 }, vp);
  const bedW = worldToScreenDist(workspace.bed_width_mm, vp.zoom);
  const bedH = worldToScreenDist(workspace.bed_height_mm, vp.zoom);

  ctx.save();
  ctx.beginPath();
  ctx.rect(bedTopLeft.x, bedTopLeft.y, bedW, bedH);
  ctx.clip();

  ctx.lineWidth = 0.5;

  // Vertical lines. A centered grid (galvo) runs out from the middle of the
  // field, so a major line crosses its center.
  for (const i of gridLineSteps(workspace.bed_width_mm, spacing, centered)) {
    const screenX = bedTopLeft.x + worldToScreenDist(gridLineOffset(workspace.bed_width_mm, spacing, i, centered), vp.zoom);
    ctx.strokeStyle = i % majorEvery === 0 ? theme.gridLineMajor : theme.gridLine;
    ctx.beginPath();
    ctx.moveTo(screenX, bedTopLeft.y);
    ctx.lineTo(screenX, bedTopLeft.y + bedH);
    ctx.stroke();
  }

  // Horizontal lines
  for (const i of gridLineSteps(workspace.bed_height_mm, spacing, centered)) {
    const screenY = bedTopLeft.y + worldToScreenDist(gridLineOffset(workspace.bed_height_mm, spacing, i, centered), vp.zoom);
    ctx.strokeStyle = i % majorEvery === 0 ? theme.gridLineMajor : theme.gridLine;
    ctx.beginPath();
    ctx.moveTo(bedTopLeft.x, screenY);
    ctx.lineTo(bedTopLeft.x + bedW, screenY);
    ctx.stroke();
  }

  ctx.restore();
}

export function drawOrigin(
  ctx: CanvasRenderingContext2D,
  workspace: Workspace,
  vp: ViewportParams,
  theme: CanvasTheme,
): void {
  const originWorld = workspace.origin === 'bottom_left'
    ? { x: 0, y: workspace.bed_height_mm }
    : { x: 0, y: 0 };
  const origin = worldToScreen(originWorld, vp);
  const half = ORIGIN_SIZE;

  ctx.strokeStyle = theme.originStroke;
  ctx.lineWidth = ORIGIN_LINE_WIDTH;

  // Horizontal line
  ctx.beginPath();
  ctx.moveTo(origin.x - half, origin.y);
  ctx.lineTo(origin.x + half, origin.y);
  ctx.stroke();

  // Vertical line
  ctx.beginPath();
  ctx.moveTo(origin.x, origin.y - half);
  ctx.lineTo(origin.x, origin.y + half);
  ctx.stroke();
}

/** Compute tick positions for a ruler axis. Exported for testing. */
export function computeRulerTicks(
  gridSpacingMm: number,
  axisLengthMm: number,
  vp: ViewportParams,
  axis: 'x' | 'y',
  displayUnit: 'mm' | 'inches' = 'mm',
  workspaceOrigin: Workspace['origin'] = 'top_left',
  centered = false,
): { screenPos: number; label: string; isMajor: boolean }[] {
  // Ticks count from the corner, or from the middle of the axis when centered
  // (galvo), with negative labels before the middle.
  const axisStart = centered ? axisLengthMm / 2 : 0;
  const stepRange = (spacing: number) => ({
    first: centered ? Math.ceil(-axisStart / spacing) : 0,
    last: Math.floor((axisLengthMm - axisStart) / spacing),
  });
  const worldFor = (axisMm: number) =>
    axis === 'y' && workspaceOrigin === 'bottom_left'
      ? axisLengthMm - axisStart - axisMm
      : axisStart + axisMm;

  if (displayUnit === 'inches') {
    const { spacingMm, majorEvery } = chooseInchInterval(vp.zoom);
    const { first, last } = stepRange(spacingMm);
    const ticks: { screenPos: number; label: string; isMajor: boolean }[] = [];

    for (let i = first; i <= last; i++) {
      const axisMm = i * spacingMm;
      const worldMm = worldFor(axisMm);
      const worldPt = axis === 'x' ? { x: worldMm, y: 0 } : { x: 0, y: worldMm };
      const screenPt = worldToScreen(worldPt, vp);
      const screenPos = axis === 'x' ? screenPt.x : screenPt.y;
      const isMajor = i % majorEvery === 0;
      if (isMajor) {
        const inchVal = axisMm / MM_PER_INCH;
        const label = Number.isInteger(inchVal) ? String(inchVal) : inchVal.toFixed(2);
        ticks.push({ screenPos, label, isMajor });
      } else {
        ticks.push({ screenPos, label: '', isMajor });
      }
    }
    return ticks;
  }

  // --- mm mode: use grid spacing directly ---
  const screenSpacing = worldToScreenDist(gridSpacingMm, vp.zoom);
  if (screenSpacing < MIN_GRID_SCREEN_PX) return [];

  const { first, last } = stepRange(gridSpacingMm);
  const ticks: { screenPos: number; label: string; isMajor: boolean }[] = [];

  for (let i = first; i <= last; i++) {
    const axisVal = i * gridSpacingMm;
    const worldVal = worldFor(axisVal);
    const worldPt = axis === 'x' ? { x: worldVal, y: 0 } : { x: 0, y: worldVal };
    const screenPt = worldToScreen(worldPt, vp);
    const screenPos = axis === 'x' ? screenPt.x : screenPt.y;
    const isMajor = i % MAJOR_GRID_INTERVAL === 0;
    if (isMajor) {
      ticks.push({ screenPos, label: String(axisVal), isMajor });
    } else {
      ticks.push({ screenPos, label: '', isMajor });
    }
  }

  return ticks;
}

export function drawRulers(
  ctx: CanvasRenderingContext2D,
  workspace: Workspace,
  vp: ViewportParams,
  gridSpacingMm: number,
  theme: CanvasTheme,
  displayUnit: 'mm' | 'inches' = 'mm',
  centered = false,
): void {
  const R = RULER_SIZE;

  ctx.save();

  // --- Corner square ---
  ctx.fillStyle = theme.rulerBg;
  ctx.fillRect(0, 0, R, R);

  // --- Top ruler ---
  ctx.fillRect(R, 0, vp.canvasWidth - R, R);

  const xTicks = computeRulerTicks(
    gridSpacingMm,
    workspace.bed_width_mm,
    vp,
    'x',
    displayUnit,
    workspace.origin,
    centered,
  );
  ctx.strokeStyle = theme.rulerTick;
  ctx.fillStyle = theme.rulerText;
  ctx.font = RULER_FONT;
  ctx.textBaseline = 'top';
  ctx.textAlign = 'center';
  ctx.lineWidth = 1;

  for (const tick of xTicks) {
    if (tick.screenPos < R) continue;
    const tickH = tick.isMajor ? R * 0.6 : R * 0.35;
    ctx.beginPath();
    ctx.moveTo(tick.screenPos, R);
    ctx.lineTo(tick.screenPos, R - tickH);
    ctx.stroke();

    if (tick.label) {
      ctx.fillText(tick.label, tick.screenPos, 2);
    }
  }

  // --- Left ruler ---
  ctx.fillStyle = theme.rulerBg;
  ctx.fillRect(0, R, R, vp.canvasHeight - R);

  const yTicks = computeRulerTicks(
    gridSpacingMm,
    workspace.bed_height_mm,
    vp,
    'y',
    displayUnit,
    workspace.origin,
    centered,
  );
  ctx.strokeStyle = theme.rulerTick;
  ctx.fillStyle = theme.rulerText;

  for (const tick of yTicks) {
    if (tick.screenPos < R) continue;
    const tickW = tick.isMajor ? R * 0.6 : R * 0.35;
    ctx.beginPath();
    ctx.moveTo(R, tick.screenPos);
    ctx.lineTo(R - tickW, tick.screenPos);
    ctx.stroke();

    if (tick.label) {
      ctx.save();
      ctx.translate(R / 2, tick.screenPos);
      ctx.rotate(-Math.PI / 2);
      ctx.textAlign = 'center';
      ctx.textBaseline = 'middle';
      ctx.fillText(tick.label, 0, 0);
      ctx.restore();
    }
  }

  // --- Bottom ruler ---
  ctx.fillStyle = theme.rulerBg;
  ctx.fillRect(R, vp.canvasHeight - R, vp.canvasWidth - R, R);

  ctx.strokeStyle = theme.rulerTick;
  ctx.fillStyle = theme.rulerText;
  ctx.textBaseline = 'bottom';
  ctx.textAlign = 'center';

  for (const tick of xTicks) {
    if (tick.screenPos < R) continue;
    const tickH = tick.isMajor ? R * 0.6 : R * 0.35;
    ctx.beginPath();
    ctx.moveTo(tick.screenPos, vp.canvasHeight - R);
    ctx.lineTo(tick.screenPos, vp.canvasHeight - R + tickH);
    ctx.stroke();

    if (tick.label) {
      ctx.fillText(tick.label, tick.screenPos, vp.canvasHeight - 2);
    }
  }

  // --- Right ruler ---
  ctx.fillStyle = theme.rulerBg;
  ctx.fillRect(vp.canvasWidth - R, R, R, vp.canvasHeight - R);

  ctx.strokeStyle = theme.rulerTick;
  ctx.fillStyle = theme.rulerText;

  for (const tick of yTicks) {
    if (tick.screenPos < R) continue;
    const tickW = tick.isMajor ? R * 0.6 : R * 0.35;
    ctx.beginPath();
    ctx.moveTo(vp.canvasWidth - R, tick.screenPos);
    ctx.lineTo(vp.canvasWidth - R + tickW, tick.screenPos);
    ctx.stroke();

    if (tick.label) {
      ctx.save();
      ctx.translate(vp.canvasWidth - R / 2, tick.screenPos);
      ctx.rotate(Math.PI / 2);
      ctx.textAlign = 'center';
      ctx.textBaseline = 'middle';
      ctx.fillText(tick.label, 0, 0);
      ctx.restore();
    }
  }

  // --- Additional corner squares ---
  ctx.fillStyle = theme.rulerBg;
  ctx.fillRect(vp.canvasWidth - R, 0, R, R);           // Top-right
  ctx.fillRect(0, vp.canvasHeight - R, R, R);           // Bottom-left
  ctx.fillRect(vp.canvasWidth - R, vp.canvasHeight - R, R, R); // Bottom-right

  ctx.restore();
}
