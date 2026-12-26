import type { CanvasTool, CanvasMouseEvent, ToolContext } from './types';
import type { ToolOverlay } from '../CanvasRenderer';
import type { Point2D } from '../../types/project';
import { parsePathData, computePathBBox } from '../drawObjects';
import { worldToScreen } from '../ViewportTransform';
import { constrainAngle } from './modifierGeometry';

const CLOSE_THRESHOLD_PX = 8;

// Everything is kept in bed coordinates. The view can zoom or pan while a path
// is being drawn, and points can land away from the pointer that placed them.
interface PenPoint {
  anchor: Point2D;
  handleIn?: Point2D;
  handleOut?: Point2D;
}

/** Where the next point would land. */
interface PenTarget {
  point: Point2D;
  /** The point is not where the pointer is: grid, artwork or Shift moved it. */
  snapped: boolean;
  /** A click here closes the path. */
  closes: boolean;
}

type PenState =
  | { type: 'idle'; hover?: PenTarget }
  | {
      type: 'placing';
      points: PenPoint[];
      target: PenTarget;
    }
  | {
      type: 'dragging';
      points: PenPoint[];
      target: PenTarget;
      dragIndex: number;
      lastPointer: Point2D;
    };

export class PenTool implements CanvasTool {
  name = 'line';
  private state: PenState = { type: 'idle' };

  onMouseDown(e: CanvasMouseEvent, ctx: ToolContext): void {
    if (this.state.type === 'dragging') return;
    const points = this.state.type === 'placing' ? this.state.points : [];
    const target = penTarget(e, points, ctx);

    if (this.state.type === 'idle') {
      // Backspace takes back pen points from here on. With other artwork still
      // selected, the same key would delete that artwork too.
      if (ctx.selectedObjectIds.length > 0) ctx.selectObjects([]);
    } else if (target.closes) {
      this.finalize(ctx, true);
      return;
    }

    points.push({ anchor: target.point });
    this.state = {
      type: 'dragging',
      points,
      target,
      lastPointer: { x: e.screenX, y: e.screenY },
      dragIndex: points.length - 1,
    };
    ctx.requestRender();
  }

  onMouseMove(e: CanvasMouseEvent, ctx: ToolContext): void {
    if (this.state.type === 'dragging') {
      const pt = this.state.points[this.state.dragIndex];
      this.state.lastPointer = { x: e.screenX, y: e.screenY };
      const { anchor } = pt;
      let handle: Point2D = { x: e.snappedX, y: e.snappedY };
      if (e.shiftKey) handle = constrainAngle(anchor, handle);

      // handleOut = cursor, handleIn = its mirror through the anchor
      pt.handleOut = handle;
      pt.handleIn = {
        x: anchor.x + (anchor.x - handle.x),
        y: anchor.y + (anchor.y - handle.y),
      };
      this.state.target = { point: handle, snapped: false, closes: false };
      ctx.requestRender();
      return;
    }

    if (this.state.type === 'placing') {
      this.state.target = penTarget(e, this.state.points, ctx);
      ctx.requestRender();
      return;
    }

    const hover = penTarget(e, [], ctx);
    const wasShown = this.state.hover?.snapped ?? false;
    this.state.hover = hover;
    if (hover.snapped || wasShown) ctx.requestRender();
  }

  onMouseLeave(ctx: ToolContext): void {
    if (this.state.type !== 'idle' || !this.state.hover) return;
    this.state = { type: 'idle' };
    ctx.requestRender();
  }

  onMouseUp(e: CanvasMouseEvent, ctx: ToolContext): void {
    if (this.state.type === 'dragging') {
      // Shift can constrain the anchor away from the actual press. Only
      // pull handles if the pointer itself travelled.
      const { lastPointer } = this.state;
      if (e.screenX !== lastPointer.x || e.screenY !== lastPointer.y) this.onMouseMove(e, ctx);
      // Check if drag was negligible (no real handle created)
      const pt = this.state.points[this.state.dragIndex];
      if (pt.handleOut) {
        const dx = pt.handleOut.x - pt.anchor.x;
        const dy = pt.handleOut.y - pt.anchor.y;
        if (Math.sqrt(dx * dx + dy * dy) < 0.5) {
          // Negligible drag — remove handles
          pt.handleOut = undefined;
          pt.handleIn = undefined;
        }
      }

      this.state = {
        type: 'placing',
        points: this.state.points,
        target: this.state.target,
      };
      ctx.requestRender();
    }
  }

  onDoubleClick(_e: CanvasMouseEvent, ctx: ToolContext): void {
    if (this.state.type === 'placing' || this.state.type === 'dragging') {
      // Remove the last point which was added by the mouseDown of this double-click
      if (this.state.points.length > 1) {
        this.state.points.pop();
      }
      this.finalize(ctx, false);
    }
  }

  onKeyDown(e: KeyboardEvent, ctx: ToolContext): void {
    if (this.state.type === 'idle') return;

    if (e.key === 'Escape') {
      this.finalize(ctx, false);
    } else if (e.key === 'Backspace') {
      if (this.state.points.length > 1) {
        this.state.points.pop();
        // A point removed mid-drag has no handles left to pull.
        this.state = {
          type: 'placing',
          points: this.state.points,
          target: this.state.target,
        };
        ctx.requestRender();
      } else {
        // Only one point left, cancel
        this.state = { type: 'idle' };
        ctx.requestRender();
      }
    }
  }

  getCursor(_ctx: ToolContext): string {
    return 'crosshair';
  }

  getOverlay(): ToolOverlay {
    if (this.state.type === 'idle') {
      const { hover } = this.state;
      if (!hover?.snapped) return { type: 'none' };
      return {
        type: 'pen-preview',
        points: [],
        current: hover.point,
        snapped: true,
        dragging: false,
        closed: false,
      };
    }

    const { points, target } = this.state;
    return {
      type: 'pen-preview',
      points: points.map((p) => ({ ...p })),
      current: target.point,
      snapped: target.snapped,
      dragging: this.state.type === 'dragging',
      closed: target.closes,
    };
  }

  reset(): void {
    this.state = { type: 'idle' };
  }

  private finalize(ctx: ToolContext, closed: boolean): void {
    const points = this.state.type !== 'idle' ? this.state.points : [];

    if (points.length < 2) {
      this.state = { type: 'idle' };
      ctx.requestRender();
      return;
    }

    const pathData = buildPenPathData(points, closed);
    const cmds = parsePathData(pathData);
    const bbox = computePathBBox(cmds);
    const bounds = {
      min: { x: bbox.minX, y: bbox.minY },
      max: { x: bbox.maxX, y: bbox.maxY },
    };

    // projectStore.addObject resolves content-type routing.
    const layerId = ctx.selectedLayerId ?? '__auto__';

    ctx.addObject('Path', layerId, { type: 'vector_path', path_data: pathData, closed }, bounds, {
      continueLines: !closed,
    });

    this.state = { type: 'idle' };
    ctx.requestRender();
  }
}

function penTarget(e: CanvasMouseEvent, points: PenPoint[], ctx: ToolContext): PenTarget {
  const landing: Point2D = { x: e.snappedX, y: e.snappedY };
  const point = e.shiftKey && points.length > 0
    ? constrainAngle(points[points.length - 1].anchor, landing)
    : landing;

  // Near the first point by hand, or pulled onto it from further away.
  let closes = false;
  if (points.length >= 2) {
    const first = worldToScreen(points[0].anchor, ctx.vp);
    const pointer: Point2D = { x: e.screenX, y: e.screenY };
    closes = [pointer, worldToScreen(landing, ctx.vp)].some(
      (p) => Math.hypot(p.x - first.x, p.y - first.y) < CLOSE_THRESHOLD_PX,
    );
  }

  return {
    point,
    snapped: Math.hypot(point.x - e.worldX, point.y - e.worldY) > 1e-6,
    closes,
  };
}

function buildPenPathData(points: PenPoint[], closed: boolean): string {
  if (points.length < 2) return '';

  const parts: string[] = [`M ${points[0].anchor.x} ${points[0].anchor.y}`];

  for (let i = 1; i < points.length; i++) {
    const prev = points[i - 1];
    const cur = points[i];
    const cp1 = prev.handleOut ?? prev.anchor;
    const cp2 = cur.handleIn ?? cur.anchor;
    parts.push(`C ${cp1.x} ${cp1.y} ${cp2.x} ${cp2.y} ${cur.anchor.x} ${cur.anchor.y}`);
  }

  if (closed) {
    const last = points[points.length - 1];
    const first = points[0];
    const cp1 = last.handleOut ?? last.anchor;
    const cp2 = first.handleIn ?? first.anchor;
    parts.push(`C ${cp1.x} ${cp1.y} ${cp2.x} ${cp2.y} ${first.anchor.x} ${first.anchor.y}`);
    parts.push('Z');
  }

  return parts.join(' ');
}
