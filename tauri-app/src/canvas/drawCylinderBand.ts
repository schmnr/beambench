import type { Workspace } from '../types/project';
import type { ViewportParams } from './ViewportTransform';
import { worldToScreen } from './ViewportTransform';
import type { CanvasTheme } from './constants';
import { RULER_FONT } from './constants';

/**
 * The part of the work area cylinder correction can mark: a strip either
 * side of the object's centre line. In drawing coordinates.
 */
export interface CylinderBand {
  /** The artwork axis the surface curves along. */
  axis: 'x' | 'y';
  /** Where the centre line crosses that axis. */
  centreMm: number;
  /** How far each side of the centre line artwork may reach. */
  halfWidthMm: number;
  /** Shown inside the band, for example "Usable width: 101.4 mm". */
  label?: string;
}

/** Whether a band can be drawn at all. */
export function cylinderBandIsDrawable(band: CylinderBand | null | undefined): band is CylinderBand {
  return band != null && Number.isFinite(band.centreMm) && Number.isFinite(band.halfWidthMm) && band.halfWidthMm > 0;
}

/** A band's identity for the cached base scene. */
export function cylinderBandSignature(band: CylinderBand | null | undefined): string {
  return cylinderBandIsDrawable(band)
    ? [band.axis, band.centreMm, band.halfWidthMm, band.label ?? ''].join(':')
    : 'none';
}

/** The band's two edges along its axis, kept inside the work area. Exported for testing. */
export function cylinderBandEdgesMm(band: CylinderBand, workspace: Workspace): { from: number; to: number; length: number } {
  const length = band.axis === 'x' ? workspace.bed_width_mm : workspace.bed_height_mm;
  return {
    from: Math.min(length, Math.max(0, band.centreMm - band.halfWidthMm)),
    to: Math.min(length, Math.max(0, band.centreMm + band.halfWidthMm)),
    length,
  };
}

/**
 * A quiet guide for cylinder correction: the work area outside the usable
 * width is dimmed, the two limits are dashed and the centre line is dotted.
 * It is drawn on the canvas only and is never part of a job or an export.
 */
export function drawCylinderBand(
  ctx: CanvasRenderingContext2D,
  band: CylinderBand | null | undefined,
  workspace: Workspace,
  vp: ViewportParams,
  theme: CanvasTheme,
): void {
  if (!cylinderBandIsDrawable(band)) return;
  const { from, to, length } = cylinderBandEdgesMm(band, workspace);
  const alongX = band.axis === 'x';
  const topLeft = worldToScreen({ x: 0, y: 0 }, vp);
  const bottomRight = worldToScreen({ x: workspace.bed_width_mm, y: workspace.bed_height_mm }, vp);
  // A position along the curving axis, in screen pixels.
  const along = (mm: number) => (alongX ? worldToScreen({ x: mm, y: 0 }, vp).x : worldToScreen({ x: 0, y: mm }, vp).y);
  const [acrossStart, acrossEnd] = alongX ? [topLeft.y, bottomRight.y] : [topLeft.x, bottomRight.x];
  const strip = (first: number, second: number) => {
    const [a, b] = [Math.min(first, second), Math.max(first, second)];
    if (b - a <= 0) return;
    if (alongX) ctx.fillRect(a, acrossStart, b - a, acrossEnd - acrossStart);
    else ctx.fillRect(acrossStart, a, acrossEnd - acrossStart, b - a);
  };
  const line = (at: number) => {
    ctx.beginPath();
    if (alongX) {
      ctx.moveTo(at, acrossStart);
      ctx.lineTo(at, acrossEnd);
    } else {
      ctx.moveTo(acrossStart, at);
      ctx.lineTo(acrossEnd, at);
    }
    ctx.stroke();
  };

  ctx.save();
  // Outside the usable width: the bed fades toward the surround.
  ctx.globalAlpha = 0.45;
  ctx.fillStyle = theme.canvasBg;
  strip(along(0), along(from));
  strip(along(to), along(length));

  ctx.globalAlpha = 1;
  ctx.strokeStyle = theme.rulerText;
  ctx.lineWidth = 1;
  ctx.setLineDash([6, 4]);
  if (from > 0) line(along(from));
  if (to < length) line(along(to));
  if (band.centreMm > 0 && band.centreMm < length) {
    ctx.globalAlpha = 0.6;
    ctx.setLineDash([2, 5]);
    line(along(band.centreMm));
  }
  ctx.setLineDash([]);

  if (band.label && Math.abs(along(to) - along(from)) > 40) {
    ctx.globalAlpha = 1;
    ctx.fillStyle = theme.rulerText;
    ctx.font = RULER_FONT;
    ctx.textBaseline = 'top';
    ctx.textAlign = 'left';
    const start = Math.min(along(from), along(to));
    if (alongX) ctx.fillText(band.label, start + 5, Math.min(acrossStart, acrossEnd) + 5);
    else ctx.fillText(band.label, Math.min(acrossStart, acrossEnd) + 5, start + 5);
  }
  ctx.restore();
}
