import type { ProjectObject, Transform2D } from '../types/project';
import type { ViewportParams } from './ViewportTransform';
import { worldToScreen, worldToScreenDist } from './ViewportTransform';

const GENERIC_FONT_FAMILIES = new Set([
  'serif', 'sans-serif', 'monospace', 'cursive', 'fantasy', 'system-ui',
  'ui-serif', 'ui-sans-serif', 'ui-monospace', 'ui-rounded',
]);

/** Safely format a font family name for CSS fontFamily or Canvas2D ctx.font. */
export function formatCssFontFamily(family: string): string {
  const trimmed = family.trim();
  if (!trimmed) return 'sans-serif';
  if (GENERIC_FONT_FAMILIES.has(trimmed.toLowerCase())) return trimmed.toLowerCase();
  if (trimmed.includes(',')) return trimmed;
  const escaped = trimmed.replace(/\\/g, '\\\\').replace(/"/g, '\\"');
  return `"${escaped}"`;
}

/** Offscreen context for text measurement (created once, reused). */
let measureCtx: CanvasRenderingContext2D | null = null;
function getMeasureCtx(): CanvasRenderingContext2D {
  if (!measureCtx) {
    const canvas = document.createElement('canvas');
    canvas.width = 1; canvas.height = 1;
    measureCtx = canvas.getContext('2d')!;
  }
  return measureCtx;
}

/** Check if a transform is effectively identity (no rotation/scale/skew). */
export function isIdentityTransform(t: Transform2D): boolean {
  const EPS = 1e-6;
  return Math.abs(t.a - 1) < EPS && Math.abs(t.b) < EPS &&
         Math.abs(t.c) < EPS && Math.abs(t.d - 1) < EPS &&
         Math.abs(t.tx) < EPS && Math.abs(t.ty) < EPS;
}

/**
 * Inverse-transform a point from the transformed coordinate frame back to
 * the untransformed frame.  The canvas transform pivots around bounds center:
 *   x' = a*(x-cx) + c*(y-cy) + tx + cx
 *   y' = b*(x-cx) + d*(y-cy) + ty + cy
 * Returns null when the matrix is singular (det ≈ 0).
 */
export function applyInverseTransformToPoint(
  transformedPt: { x: number; y: number },
  transform: Transform2D,
  bounds: { min: { x: number; y: number }; max: { x: number; y: number } },
): { x: number; y: number } | null {
  const det = transform.a * transform.d - transform.c * transform.b;
  if (Math.abs(det) < 1e-10) return null;
  const cx = (bounds.min.x + bounds.max.x) / 2;
  const cy = (bounds.min.y + bounds.max.y) / 2;
  const dx = transformedPt.x - cx - transform.tx;
  const dy = transformedPt.y - cy - transform.ty;
  const invDet = 1 / det;
  return {
    x: (transform.d * dx - transform.c * dy) * invDet + cx,
    y: (-transform.b * dx + transform.a * dy) * invDet + cy,
  };
}

/** Compute effective text layout mode (on_path + straight → 'path'). */
function getEffectiveLayout(d: { layout_mode?: string; on_path?: boolean; transform_style?: string }): string {
  if (d.transform_style && d.transform_style !== 'none') return 'transform';
  const mode = d.layout_mode ?? 'straight';
  if (d.on_path && mode === 'straight') return 'path';
  return mode;
}

interface CaretLine {
  text: string;
  sourceStart: number;
}

function measureLineWidth(
  ctx: CanvasRenderingContext2D,
  text: string,
  letterSpacing: number,
): number {
  let width = 0;
  for (const char of text) width += ctx.measureText(char).width;
  return width + letterSpacing * Math.max(0, text.length - 1);
}

/** Mirror the backend's word wrapping closely enough to place the DOM caret. */
function buildCaretLines(
  content: string,
  ctx: CanvasRenderingContext2D,
  letterSpacing: number,
  maxWidth: number | null,
): CaretLine[] {
  const result: CaretLine[] = [];
  let sourceOffset = 0;
  for (const rawLine of content.split('\n')) {
    if (!maxWidth || measureLineWidth(ctx, rawLine, letterSpacing) <= maxWidth) {
      result.push({ text: rawLine, sourceStart: sourceOffset });
      sourceOffset += rawLine.length + 1;
      continue;
    }

    const words = Array.from(rawLine.matchAll(/\S+/g));
    if (words.length === 0) {
      result.push({ text: '', sourceStart: sourceOffset });
      sourceOffset += rawLine.length + 1;
      continue;
    }

    let current = '';
    let currentStart = sourceOffset + (words[0].index ?? 0);
    for (const match of words) {
      const word = match[0];
      const candidate = current ? `${current} ${word}` : word;
      if (!current || measureLineWidth(ctx, candidate, letterSpacing) <= maxWidth) {
        current = candidate;
      } else {
        result.push({ text: current, sourceStart: currentStart });
        current = word;
        currentStart = sourceOffset + (match.index ?? 0);
      }
    }
    result.push({ text: current, sourceStart: currentStart });
    sourceOffset += rawLine.length + 1;
  }
  return result.length > 0 ? result : [{ text: '', sourceStart: 0 }];
}

/**
 * Convert a world-space click inside a text object into a caret index
 * (character offset into the content string, accounting for newlines).
 *
 * Mirrors drawText() from drawObjects.ts for straight text only.
 * Returns null when caret-at-click is not possible (non-straight layout,
 * non-identity transform), signaling caller to use select-all instead.
 */
export function getCaretIndexFromClick(
  worldClick: { x: number; y: number },
  obj: ProjectObject,
  vp: ViewportParams,
): number | null {
  if (obj.data.type !== 'text') return null;
  const d = obj.data;

  // Non-straight layout (path/bend): can't measure character positions
  if (getEffectiveLayout(d) !== 'straight') return null;

  // Non-identity transform: inverse-map the click to untransformed space
  let effectiveClick = worldClick;
  if (!isIdentityTransform(obj.transform)) {
    const invPt = applyInverseTransformToPoint(worldClick, obj.transform, obj.bounds);
    if (!invPt) return null; // singular matrix
    effectiveClick = invPt;
  }

  const ctx = getMeasureCtx();
  const fontSize = worldToScreenDist(d.font_size_mm, vp.zoom);
  const style = `${d.italic ? 'italic ' : ''}${d.bold ? 'bold ' : ''}`;
  ctx.font = `${style}${fontSize}px ${formatCssFontFamily(d.font_family)}`;

  const topLeft = worldToScreen(obj.bounds.min, vp);
  const screenClick = worldToScreen(effectiveClick, vp);
  const maxWidthPx = d.max_width != null && d.max_width > 0
    ? worldToScreenDist(d.max_width, vp.zoom)
    : null;
  const boundsW = maxWidthPx ?? worldToScreenDist(obj.bounds.max.x - obj.bounds.min.x, vp.zoom);
  const boundsH = worldToScreenDist(obj.bounds.max.y - obj.bounds.min.y, vp.zoom);
  const letterSpacing = d.h_spacing ? worldToScreenDist(d.h_spacing, vp.zoom) : 0;
  const displayText = d.upper_case ? d.content.toUpperCase() : d.content;
  const lines = buildCaretLines(displayText, ctx, letterSpacing, maxWidthPx);
  const lineHeight = Math.max(fontSize * 0.2, fontSize + (d.v_spacing ? worldToScreenDist(d.v_spacing, vp.zoom) : 0));
  const totalTextH = lines.length > 1 ? fontSize + (lines.length - 1) * lineHeight : fontSize;

  // Vertical alignment baseline (matches drawText)
  let baseY: number;
  if (d.alignment_v === 'middle') baseY = topLeft.y + (boundsH - totalTextH) / 2;
  else if (d.alignment_v === 'bottom') baseY = topLeft.y + boundsH - totalTextH;
  else baseY = topLeft.y;

  // Determine which line was clicked
  const relY = screenClick.y - baseY;
  const rawLineIdx = Number.isFinite(relY / lineHeight) ? Math.floor(relY / lineHeight) : 0;
  const lineIdx = Math.max(0, Math.min(lines.length - 1, rawLineIdx));

  // Measure character widths for that line (matches drawText per-char measurement).
  // Track UTF-16 code unit offsets so surrogate pairs map cleanly to textarea indices.
  const lineText = lines[lineIdx].text;
  const charWidths: number[] = [];
  const charUtf16Offsets: number[] = [];
  let naturalW = 0;
  let utf16Offset = 0;
  for (const ch of lineText) {
    charUtf16Offsets.push(utf16Offset);
    const cw = ctx.measureText(ch).width;
    charWidths.push(cw);
    naturalW += cw;
    utf16Offset += ch.length;
  }
  const totalW = naturalW + letterSpacing * Math.max(0, charWidths.length - 1);

  // Line starting X (matches drawText alignment)
  let sx = topLeft.x;
  if (d.alignment === 'center') sx = topLeft.x + (boundsW - totalW) / 2;
  else if (d.alignment === 'right') sx = topLeft.x + boundsW - totalW;

  // Find character index by bisecting at character midpoints (flipped for RTL)
  const rawRelX = screenClick.x - sx;
  const relX = d.rtl ? totalW - rawRelX : rawRelX;
  let cx = 0;
  let charInLine = lineText.length; // default: past end
  for (let i = 0; i < charWidths.length; i++) {
    const mid = cx + charWidths[i] / 2;
    if (relX < mid) { charInLine = charUtf16Offsets[i]; break; }
    cx += charWidths[i] + letterSpacing;
  }

  const flatIndex = lines[lineIdx].sourceStart + Math.min(charInLine, lineText.length);

  return Math.min(flatIndex, d.content.length);
}
