import type { Workspace } from '../types/project';
import type { ViewportParams } from './ViewportTransform';
import { worldToScreen, worldToScreenDist } from './ViewportTransform';
import type { CanvasTheme } from './constants';
import { MM_PER_INCH, mmToDisplay } from '../utils/lengthUnits';
import {
  BED_LINE_WIDTH,
  MAJOR_GRID_INTERVAL,
  MIN_GRID_SCREEN_PX,
  MIN_INCH_LABEL_SCREEN_PX,
  ORIGIN_SIZE,
  ORIGIN_LINE_WIDTH,
  RULER_FONT,
  RULER_SIZE,
} from './constants';

/** Whole-inch and even-fraction steps, the only ones a thinned inch grid uses. */
function isNeatInchStep(inches: number): boolean {
  const near = (value: number) => Math.abs(value - Math.round(value)) < 1e-6;
  if (inches < 1) return near(1 / inches);
  const lead = inches / 10 ** Math.floor(Math.log10(inches) + 1e-9);
  return [1, 2, 5].some((step) => Math.abs(lead - step) < 1e-6);
}

const RGBA_RE = /^rgba?\(\s*([\d.]+)\s*,\s*([\d.]+)\s*,\s*([\d.]+)(?:\s*,\s*([\d.]+))?\s*\)$/;

function parseShadowRgba(color: string): [number, number, number, number] | null {
  const match = RGBA_RE.exec(color.trim());
  if (!match) return null;
  const r = Number(match[1]);
  const g = Number(match[2]);
  const b = Number(match[3]);
  const a = match[4] === undefined ? 1 : Number(match[4]);
  if (![r, g, b, a].every(Number.isFinite) || a <= 0) return null;
  return [r, g, b, a];
}

function addShadowStops(gradient: CanvasGradient, rgba: [number, number, number, number]): void {
  const [r, g, b, a] = rgba;
  const at = (factor: number) => `rgba(${r}, ${g}, ${b}, ${+(a * factor).toFixed(4)})`;
  gradient.addColorStop(0, at(0.5));
  gradient.addColorStop(0.3, at(0.24));
  gradient.addColorStop(0.65, at(0.06));
  gradient.addColorStop(1, `rgba(${r}, ${g}, ${b}, 0)`);
}

/**
 * Draw a soft drop shadow around the bed rectangle using edge linear gradients
 * and corner radial gradients instead of `ctx.shadowBlur`. On WebView2 / Skia
 * Canvas2D, a large `shadowBlur` triggers a slow full-bed Gaussian blur filter
 * pass on every drag, pan, and zoom frame.
 */
function drawBedShadow(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  w: number,
  h: number,
  theme: CanvasTheme,
): void {
  const blur = theme.bedShadowBlur;
  if (blur <= 0 || w <= 0 || h <= 0) return;
  if (typeof ctx.createLinearGradient !== 'function' || typeof ctx.createRadialGradient !== 'function') return;
  const rgba = parseShadowRgba(theme.bedShadowColor);
  if (!rgba) return;

  const sy = y + theme.bedShadowOffsetY;

  // Fill the thin overhang strip between the bed bottom and the shifted shadow bottom.
  if (theme.bedShadowOffsetY > 0) {
    const [r, g, b, a] = rgba;
    ctx.fillStyle = `rgba(${r}, ${g}, ${b}, ${+(a * 0.5).toFixed(4)})`;
    ctx.fillRect(x, y + h, w, Math.min(theme.bedShadowOffsetY, h));
  }

  // Four outer edge gradient strips.
  const edges: [number, number, number, number, number, number, number, number][] = [
    [x, sy, x, sy - blur, x, sy - blur, w, blur], // top
    [x, sy + h, x, sy + h + blur, x, sy + h, w, blur], // bottom
    [x, sy, x - blur, sy, x - blur, sy, blur, h], // left
    [x + w, sy, x + w + blur, sy, x + w, sy, blur, h], // right
  ];
  for (const [gx0, gy0, gx1, gy1, rx, ry, rw, rh] of edges) {
    const grad = ctx.createLinearGradient(gx0, gy0, gx1, gy1);
    addShadowStops(grad, rgba);
    ctx.fillStyle = grad;
    ctx.fillRect(rx, ry, rw, rh);
  }

  // Four outer corner radial gradients.
  const corners: [number, number, number, number][] = [
    [x, sy, x - blur, sy - blur],
    [x + w, sy, x + w, sy - blur],
    [x, sy + h, x - blur, sy + h],
    [x + w, sy + h, x + w, sy + h],
  ];
  for (const [cx, cy, rx, ry] of corners) {
    const grad = ctx.createRadialGradient(cx, cy, 0, cx, cy, blur);
    addShadowStops(grad, rgba);
    ctx.fillStyle = grad;
    ctx.fillRect(rx, ry, blur, blur);
  }
}

export function drawBed(
  ctx: CanvasRenderingContext2D,
  workspace: Workspace,
  vp: ViewportParams,
  theme: CanvasTheme,
  options?: { skipShadow?: boolean },
): void {
  const topLeft = worldToScreen({ x: 0, y: 0 }, vp);
  const bedW = worldToScreenDist(workspace.bed_width_mm, vp.zoom);
  const bedH = worldToScreenDist(workspace.bed_height_mm, vp.zoom);

  if (!options?.skipShadow) {
    drawBedShadow(ctx, topLeft.x, topLeft.y, bedW, bedH, theme);
  }

  ctx.fillStyle = theme.bedFill;
  ctx.fillRect(topLeft.x, topLeft.y, bedW, bedH);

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

/**
 * The lines to draw for a grid and its ruler. Zoomed out, lines closer than
 * MIN_GRID_SCREEN_PX thin out to every 2nd, 5th, 10th, 20th... grid line, so
 * each one drawn is still a line the project snaps to. An inch grid thins to
 * steps that keep landing on whole inches. Null for no usable grid.
 */
function visibleGrid(
  gridSpacingMm: number,
  zoom: number,
  displayUnit: 'mm' | 'inches',
): { spacing: number; majorEvery: number } | null {
  const screenSpacing = worldToScreenDist(gridSpacingMm, zoom);
  if (!Number.isFinite(screenSpacing) || screenSpacing <= 0) return null;
  const spacingInches = gridSpacingMm / MM_PER_INCH;
  let every = 0;
  if (displayUnit === 'inches') {
    const first = Math.max(1, Math.ceil(MIN_GRID_SCREEN_PX / screenSpacing));
    for (let step = first; step <= first * 20 && every === 0; step++) {
      if (step === 1 || isNeatInchStep(spacingInches * step)) every = step;
    }
  }
  for (let decade = 1; every === 0; decade *= 10) {
    every = [1, 2, 5].map((step) => step * decade)
      .find((step) => screenSpacing * step >= MIN_GRID_SCREEN_PX) ?? 0;
  }
  const spacing = gridSpacingMm * every;
  if (displayUnit === 'mm') return { spacing, majorEvery: MAJOR_GRID_INTERVAL };

  // Label whole inches, or every fifth one when their labels would touch.
  const perInch = Math.max(1, 1 / (spacingInches * every));
  if (Math.abs(perInch - Math.round(perInch)) > 1e-6) return { spacing, majorEvery: MAJOR_GRID_INTERVAL };
  const labelPx = worldToScreenDist(spacing, zoom) * Math.round(perInch);
  return {
    spacing,
    majorEvery: Math.round(perInch) * (labelPx >= MIN_INCH_LABEL_SCREEN_PX ? 1 : MAJOR_GRID_INTERVAL),
  };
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
  const visible = visibleGrid(gridSpacingMm, vp.zoom, displayUnit);
  if (visible === null) return;
  const { spacing, majorEvery } = visible;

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
    : workspace.origin === 'top_right'
      ? { x: workspace.bed_width_mm, y: 0 }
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
  const worldFor = (axisMm: number) => {
    if (axis === 'y' && workspaceOrigin === 'bottom_left') {
      return axisLengthMm - axisStart - axisMm;
    }
    if (axis === 'x' && workspaceOrigin === 'top_right') {
      return axisLengthMm - axisStart - axisMm;
    }
    return axisStart + axisMm;
  };

  // The same lines drawGrid draws.
  const visible = visibleGrid(gridSpacingMm, vp.zoom, displayUnit);
  if (visible === null) return [];
  const { spacing, majorEvery } = visible;
  const { first, last } = stepRange(spacing);
  const ticks: { screenPos: number; label: string; isMajor: boolean }[] = [];

  for (let i = first; i <= last; i++) {
    const axisMm = i * spacing;
    const worldMm = worldFor(axisMm);
    const worldPt = axis === 'x' ? { x: worldMm, y: 0 } : { x: 0, y: worldMm };
    const screenPt = worldToScreen(worldPt, vp);
    const screenPos = axis === 'x' ? screenPt.x : screenPt.y;
    const isMajor = i % majorEvery === 0;
    // Rounding drops the float noise of a fractional spacing.
    const label = isMajor ? String(Number(mmToDisplay(axisMm, displayUnit).toFixed(3))) : '';
    ticks.push({ screenPos, label, isMajor });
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
