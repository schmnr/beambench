import type { ProjectObject } from '../types/project';
import type { GridArraySizingMode, GridSpacingMode } from '../types/vector';

export interface GridArraySizingParams {
  rows: number;
  cols: number;
  sizingModeX: GridArraySizingMode;
  sizingModeY: GridArraySizingMode;
  totalWidthMm?: number;
  totalHeightMm?: number;
  hSpacingMm: number;
  vSpacingMm: number;
  spacingMode: GridSpacingMode;
  xColShiftMm?: number;
  yRowShiftMm?: number;
  halfShift?: boolean;
  reverseH?: boolean;
  reverseV?: boolean;
}

interface FootprintBounds {
  width: number;
  height: number;
}

function sourceSize(objects: ProjectObject[]) {
  let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
  for (const { bounds } of objects) {
    minX = Math.min(minX, bounds.min.x);
    minY = Math.min(minY, bounds.min.y);
    maxX = Math.max(maxX, bounds.max.x);
    maxY = Math.max(maxY, bounds.max.y);
  }
  return { width: maxX - minX, height: maxY - minY };
}

function gridCellTranslation(
  params: GridArraySizingParams,
  row: number,
  col: number,
  effH: number,
  effV: number,
): { tx: number; ty: number } {
  const effectiveCol = params.reverseH ? -col : col;
  const effectiveRow = params.reverseV ? -row : row;
  let tx = effectiveCol * effH + (params.xColShiftMm ?? 0) * effectiveRow;
  const ty = effectiveRow * effV + (params.yRowShiftMm ?? 0) * effectiveCol;
  if (params.halfShift && row % 2 === 1) {
    tx += effH / 2;
  }
  return { tx, ty };
}

export function computeGridArrayFootprint(
  objects: ProjectObject[],
  params: GridArraySizingParams,
): FootprintBounds {
  if (objects.length === 0) {
    return { width: 0, height: 0 };
  }
  return gridExtents(sourceSize(objects), params);
}

function gridExtents(size: FootprintBounds, params: GridArraySizingParams) {
  const edge = params.spacingMode === 'edgeToEdge';
  const effH = params.hSpacingMm + (edge ? size.width : 0);
  const effV = params.vSpacingMm + (edge ? size.height : 0);
  let minX = 0, minY = 0, maxX = 0, maxY = 0;
  const last = Math.max(0, params.rows - 1);
  // Half-shift gives odd and even rows different x offsets. Only their
  // endpoints can be extrema, even with reversed axes and negative spacing.
  for (const row of [0, Math.min(1, last), Math.max(0, last - 1), last]) {
    for (const col of [0, Math.max(0, params.cols - 1)]) {
      const { tx, ty } = gridCellTranslation(params, row, col, effH, effV);
      minX = Math.min(minX, tx);
      minY = Math.min(minY, ty);
      maxX = Math.max(maxX, tx);
      maxY = Math.max(maxY, ty);
    }
  }
  return { width: size.width + maxX - minX, height: size.height + maxY - minY };
}

function fitsTotals(footprint: FootprintBounds, params: GridArraySizingParams): boolean {
  const epsilon = 1e-9;
  if (params.sizingModeX === 'total' && footprint.width - (params.totalWidthMm ?? 0) > epsilon) {
    return false;
  }
  if (params.sizingModeY === 'total' && footprint.height - (params.totalHeightMm ?? 0) > epsilon) {
    return false;
  }
  return true;
}

function leftoverForCandidate(footprint: FootprintBounds, params: GridArraySizingParams): number {
  let leftover = 0;
  if (params.sizingModeX === 'total') {
    leftover += Math.max(0, (params.totalWidthMm ?? footprint.width) - footprint.width);
  }
  if (params.sizingModeY === 'total') {
    leftover += Math.max(0, (params.totalHeightMm ?? footprint.height) - footprint.height);
  }
  return leftover;
}

export function fitGridArrayCounts(
  objects: ProjectObject[],
  params: GridArraySizingParams,
  maxAxisCount = 100,
): { rows: number; cols: number } {
  if (objects.length === 0 || (params.sizingModeX === 'count' && params.sizingModeY === 'count')) {
    return { rows: Math.max(1, params.rows), cols: Math.max(1, params.cols) };
  }

  const size = sourceSize(objects);
  let best: { rows: number; cols: number; leftover: number } | null = null;
  const rowValues = params.sizingModeY === 'total'
    ? Array.from({ length: maxAxisCount }, (_, index) => index + 1)
    : [Math.max(1, params.rows)];
  const colValues = params.sizingModeX === 'total'
    ? Array.from({ length: maxAxisCount }, (_, index) => index + 1)
    : [Math.max(1, params.cols)];

  for (const rows of rowValues) {
    for (const cols of colValues) {
      const candidate = { ...params, rows, cols };
      const footprint = gridExtents(size, candidate);
      if (!fitsTotals(footprint, candidate)) {
        continue;
      }
      const leftover = leftoverForCandidate(footprint, candidate);
      if (!best) {
        best = { rows, cols, leftover };
        continue;
      }
      const candidateCells = rows * cols;
      const bestCells = best.rows * best.cols;
      if (
        candidateCells > bestCells
        || (candidateCells === bestCells && cols > best.cols)
        || (candidateCells === bestCells && cols === best.cols && rows > best.rows)
        || (candidateCells === bestCells
          && cols === best.cols
          && rows === best.rows
          && leftover < best.leftover)
      ) {
        best = { rows, cols, leftover };
      }
    }
  }

  if (best) {
    return { rows: best.rows, cols: best.cols };
  }
  return {
    rows: params.sizingModeY === 'total' ? 1 : Math.max(1, params.rows),
    cols: params.sizingModeX === 'total' ? 1 : Math.max(1, params.cols),
  };
}
