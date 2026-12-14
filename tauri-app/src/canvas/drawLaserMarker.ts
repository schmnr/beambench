import type { Point2D } from '../types/project';
import type { CanvasMarkerTone, CanvasTheme } from './constants';

// Laser position marker (mockup notes 3.4), in screen pixels.
export const LASER_MARKER_GLOW_RADIUS = 22;
export const LASER_MARKER_RING_RADIUS = 6.5;
export const LASER_MARKER_DOT_RADIUS = 2;
export const LASER_MARKER_TICK_INNER = 13;
export const LASER_MARKER_TICK_OUTER = 18;
export const LASER_MARKER_LINE_WIDTH = 1.5;

/**
 * Ring, centre dot and four ticks in the machine-state colour, with a soft
 * static glow only while running. Nothing here animates, so reduced motion
 * needs no special case and no redraw loop is started.
 */
export function drawLaserPositionMarker(
  ctx: CanvasRenderingContext2D,
  screen: Point2D,
  theme: CanvasTheme,
  tone: CanvasMarkerTone,
): void {
  const color = theme.markerColors[tone];
  const { x, y } = screen;

  ctx.save();
  ctx.setLineDash([]);

  if (tone === 'running' && typeof ctx.createRadialGradient === 'function') {
    const glow = ctx.createRadialGradient(x, y, 0, x, y, LASER_MARKER_GLOW_RADIUS);
    glow.addColorStop(0, theme.markerGlow);
    glow.addColorStop(1, theme.markerGlowEdge);
    ctx.fillStyle = glow;
    ctx.beginPath();
    ctx.arc(x, y, LASER_MARKER_GLOW_RADIUS, 0, Math.PI * 2);
    ctx.fill();
  }

  ctx.strokeStyle = color;
  ctx.fillStyle = color;
  ctx.lineWidth = LASER_MARKER_LINE_WIDTH;
  ctx.lineCap = 'round';

  ctx.beginPath();
  ctx.arc(x, y, LASER_MARKER_RING_RADIUS, 0, Math.PI * 2);
  ctx.stroke();

  ctx.beginPath();
  ctx.arc(x, y, LASER_MARKER_DOT_RADIUS, 0, Math.PI * 2);
  ctx.fill();

  const a = LASER_MARKER_TICK_INNER;
  const b = LASER_MARKER_TICK_OUTER;
  ctx.beginPath();
  ctx.moveTo(x - a, y);
  ctx.lineTo(x - b, y);
  ctx.moveTo(x + a, y);
  ctx.lineTo(x + b, y);
  ctx.moveTo(x, y - a);
  ctx.lineTo(x, y - b);
  ctx.moveTo(x, y + a);
  ctx.lineTo(x, y + b);
  ctx.stroke();

  ctx.restore();
}
