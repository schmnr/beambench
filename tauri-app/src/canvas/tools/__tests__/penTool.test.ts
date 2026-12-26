import { beforeEach, describe, expect, it, vi } from 'vitest';
import { PenTool } from '../PenTool';
import type { CanvasMouseEvent, ToolContext } from '../types';
import { screenToWorld, worldToScreen, type ViewportParams } from '../../ViewportTransform';

const defaultVp: ViewportParams = {
  offset: { x: 200, y: 200 },
  zoom: 100,
  canvasWidth: 800,
  canvasHeight: 600,
};

function makeMouseEvent(overrides: Partial<CanvasMouseEvent> = {}): CanvasMouseEvent {
  return {
    screenX: 0, screenY: 0,
    worldX: 0, worldY: 0,
    snappedX: 0, snappedY: 0,
    button: 0, shiftKey: false, ctrlKey: false, altKey: false,
    ...overrides,
  };
}

function makeToolContext(overrides: Partial<ToolContext> = {}): ToolContext {
  return {
    vp: defaultVp,
    objects: [],
    selectedObjectIds: [],
    selectedLayerId: 'layer1',
    layers: [{ id: 'layer1', enabled: true }],
    transformLocks: { move_enabled: true, size_enabled: true, rotate_enabled: true, shear_enabled: true },
    snapEnabled: false,
    snapToObjects: false,
    gridSpacingMm: 10,
    selectObjects: vi.fn(),
    toggleObjectSelection: vi.fn(),
    addObject: vi.fn().mockResolvedValue(undefined),
    updateObject: vi.fn(),
    rotateObjects: vi.fn(),
    shearObjects: vi.fn(),
    updateObjectBoundsBatch: vi.fn(),
    scaleAndRotateObjects: vi.fn().mockResolvedValue(undefined),
    setCursorWorldPos: vi.fn(),
    setStatusMessage: vi.fn(),
    requestRender: vi.fn(),
    ...overrides,
  };
}

describe('PenTool', () => {
  let tool: PenTool;

  beforeEach(() => {
    tool = new PenTool();
  });

  it('starts in idle state with no overlay', () => {
    expect(tool.getOverlay().type).toBe('none');
  });

  it('click places first point and enters drawing state', () => {
    const ctx = makeToolContext();

    tool.onMouseDown(makeMouseEvent({ snappedX: 10, snappedY: 20, screenX: 100, screenY: 200 }), ctx);
    tool.onMouseUp(makeMouseEvent({ screenX: 100, screenY: 200 }), ctx);

    const overlay = tool.getOverlay();
    expect(overlay.type).toBe('pen-preview');
    if (overlay.type === 'pen-preview') {
      expect(overlay.points).toHaveLength(1);
      expect(overlay.points[0].anchor).toEqual({ x: 10, y: 20 });
    }
  });

  it.each([false, true])('pulls symmetric handles to release (partial preview %s)', (preview) => {
    const tool = new PenTool();
    const ctx = makeToolContext();
    tool.onMouseDown(makeMouseEvent({ screenX: 400, screenY: 300 }), ctx);
    if (preview) tool.onMouseMove(makeMouseEvent({ screenX: 410, screenY: 300, snappedX: 5 }), ctx);
    tool.onMouseUp(makeMouseEvent({ screenX: 420, screenY: 300, snappedX: 10 }), ctx);
    expect(tool.getOverlay()).toMatchObject({
      type: 'pen-preview', dragging: false,
      points: [{ handleOut: { x: 10, y: 0 }, handleIn: { x: -10, y: 0 } }],
    });
  });

  it('click-and-drag creates symmetric handles', () => {
    const ctx = makeToolContext();

    // Click at origin
    tool.onMouseDown(makeMouseEvent({ snappedX: 0, snappedY: 0, screenX: 400, screenY: 300 }), ctx);

    // Drag right
    tool.onMouseMove(makeMouseEvent({ snappedX: 50, snappedY: 0, screenX: 500, screenY: 300 }), ctx);

    const overlay = tool.getOverlay();
    expect(overlay.type).toBe('pen-preview');
    if (overlay.type === 'pen-preview') {
      expect(overlay.dragging).toBe(true);
      const pt = overlay.points[0];
      // handleOut = cursor position
      expect(pt.handleOut).toEqual({ x: 50, y: 0 });
      // handleIn = mirror through anchor
      expect(pt.handleIn).toEqual({ x: -50, y: 0 });
    }

    // Release
    tool.onMouseUp(makeMouseEvent({ screenX: 500, screenY: 300 }), ctx);

    const overlay2 = tool.getOverlay();
    if (overlay2.type === 'pen-preview') {
      expect(overlay2.dragging).toBe(false);
      expect(overlay2.points[0].handleOut).toEqual({ x: 50, y: 0 });
    }
  });

  it('multiple points build path correctly', () => {
    const ctx = makeToolContext();

    // Point 1
    tool.onMouseDown(makeMouseEvent({ snappedX: 0, snappedY: 0, screenX: 100, screenY: 100 }), ctx);
    tool.onMouseUp(makeMouseEvent({ screenX: 100, screenY: 100 }), ctx);

    // Point 2
    tool.onMouseDown(makeMouseEvent({ snappedX: 50, snappedY: 50, screenX: 200, screenY: 200 }), ctx);
    tool.onMouseUp(makeMouseEvent({ screenX: 200, screenY: 200 }), ctx);

    // Point 3
    tool.onMouseDown(makeMouseEvent({ snappedX: 100, snappedY: 0, screenX: 300, screenY: 100 }), ctx);
    tool.onMouseUp(makeMouseEvent({ screenX: 300, screenY: 100 }), ctx);

    const overlay = tool.getOverlay();
    if (overlay.type === 'pen-preview') {
      expect(overlay.points).toHaveLength(3);
    }
  });

  it('double-click finalizes path with C commands', () => {
    const addObject = vi.fn().mockResolvedValue(undefined);
    const ctx = makeToolContext({ addObject });

    // Point 1 with handles
    tool.onMouseDown(makeMouseEvent({ snappedX: 0, snappedY: 0, screenX: 100, screenY: 100 }), ctx);
    tool.onMouseMove(makeMouseEvent({ snappedX: 10, snappedY: 0, screenX: 110, screenY: 100 }), ctx);
    tool.onMouseUp(makeMouseEvent({ screenX: 110, screenY: 100 }), ctx);

    // Point 2
    tool.onMouseDown(makeMouseEvent({ snappedX: 50, snappedY: 50, screenX: 200, screenY: 200 }), ctx);
    tool.onMouseUp(makeMouseEvent({ screenX: 200, screenY: 200 }), ctx);

    // Point 3
    tool.onMouseDown(makeMouseEvent({ snappedX: 100, snappedY: 0, screenX: 300, screenY: 100 }), ctx);
    tool.onMouseUp(makeMouseEvent({ screenX: 300, screenY: 100 }), ctx);

    // Double-click finalizes (the double-click mouseDown would add a 4th point, then onDoubleClick pops it)
    tool.onMouseDown(makeMouseEvent({ snappedX: 120, snappedY: 10, screenX: 320, screenY: 110 }), ctx);
    tool.onDoubleClick!(makeMouseEvent({ snappedX: 120, snappedY: 10, screenX: 320, screenY: 110 }), ctx);

    expect(addObject).toHaveBeenCalledTimes(1);
    const [name, layerId, data, bounds] = addObject.mock.calls[0];
    expect(name).toBe('Path');
    expect(layerId).toBe('layer1');
    expect(data.type).toBe('vector_path');
    expect(data.closed).toBe(false);
    expect(data.path_data).toContain('M ');
    expect(data.path_data).toContain('C ');
    expect(bounds.min).toBeDefined();
    expect(bounds.max).toBeDefined();
  });

  it('Escape finalizes partial path', () => {
    const addObject = vi.fn().mockResolvedValue(undefined);
    const ctx = makeToolContext({ addObject });

    // Two points
    tool.onMouseDown(makeMouseEvent({ snappedX: 0, snappedY: 0, screenX: 100, screenY: 100 }), ctx);
    tool.onMouseUp(makeMouseEvent({ screenX: 100, screenY: 100 }), ctx);
    tool.onMouseDown(makeMouseEvent({ snappedX: 50, snappedY: 50, screenX: 200, screenY: 200 }), ctx);
    tool.onMouseUp(makeMouseEvent({ screenX: 200, screenY: 200 }), ctx);

    tool.onKeyDown!(new KeyboardEvent('keydown', { key: 'Escape' }), ctx);

    expect(addObject).toHaveBeenCalledTimes(1);
    expect(tool.getOverlay().type).toBe('none');
  });

  it('Backspace removes last point', () => {
    const ctx = makeToolContext();

    // Three points
    tool.onMouseDown(makeMouseEvent({ snappedX: 0, snappedY: 0, screenX: 100, screenY: 100 }), ctx);
    tool.onMouseUp(makeMouseEvent({ screenX: 100, screenY: 100 }), ctx);
    tool.onMouseDown(makeMouseEvent({ snappedX: 50, snappedY: 50, screenX: 200, screenY: 200 }), ctx);
    tool.onMouseUp(makeMouseEvent({ screenX: 200, screenY: 200 }), ctx);
    tool.onMouseDown(makeMouseEvent({ snappedX: 100, snappedY: 0, screenX: 300, screenY: 100 }), ctx);
    tool.onMouseUp(makeMouseEvent({ screenX: 300, screenY: 100 }), ctx);

    const overlay1 = tool.getOverlay();
    if (overlay1.type === 'pen-preview') {
      expect(overlay1.points).toHaveLength(3);
    }

    tool.onKeyDown!(new KeyboardEvent('keydown', { key: 'Backspace' }), ctx);

    const overlay2 = tool.getOverlay();
    if (overlay2.type === 'pen-preview') {
      expect(overlay2.points).toHaveLength(2);
    }
  });

  it('Backspace while dragging a handle removes that point and keeps drawing', () => {
    const ctx = makeToolContext();
    tool.onMouseDown(makeMouseEvent({ snappedX: 0, screenX: 100 }), ctx);
    tool.onMouseUp(makeMouseEvent({ screenX: 100 }), ctx);
    tool.onMouseDown(makeMouseEvent({ snappedX: 50, screenX: 200 }), ctx);
    tool.onMouseMove(makeMouseEvent({ snappedX: 60, screenX: 220 }), ctx);

    tool.onKeyDown(new KeyboardEvent('keydown', { key: 'Backspace' }), ctx);
    tool.onMouseMove(makeMouseEvent({ snappedX: 65, screenX: 230 }), ctx);
    tool.onMouseUp(makeMouseEvent({ screenX: 230 }), ctx);

    const overlay = tool.getOverlay();
    expect(overlay).toMatchObject({ type: 'pen-preview', dragging: false });
    if (overlay.type === 'pen-preview') expect(overlay.points).toHaveLength(1);
  });

  it('clears the selection when a path starts, so Backspace cannot delete other artwork', () => {
    const selectObjects = vi.fn();
    const ctx = makeToolContext({ selectedObjectIds: ['other'], selectObjects });
    tool.onMouseDown(makeMouseEvent({ screenX: 100 }), ctx);
    expect(selectObjects).toHaveBeenCalledWith([]);
  });

  it('Backspace with one point cancels', () => {
    const ctx = makeToolContext();

    tool.onMouseDown(makeMouseEvent({ snappedX: 0, snappedY: 0, screenX: 100, screenY: 100 }), ctx);
    tool.onMouseUp(makeMouseEvent({ screenX: 100, screenY: 100 }), ctx);

    tool.onKeyDown!(new KeyboardEvent('keydown', { key: 'Backspace' }), ctx);
    expect(tool.getOverlay().type).toBe('none');
  });

  it('click near first point closes path', () => {
    const addObject = vi.fn().mockResolvedValue(undefined);
    const ctx = makeToolContext({ addObject });

    // Point 1 at screen (100, 100)
    tool.onMouseDown(makeMouseEvent({ snappedX: 0, snappedY: 0, screenX: 100, screenY: 100 }), ctx);
    tool.onMouseUp(makeMouseEvent({ screenX: 100, screenY: 100 }), ctx);

    // Point 2
    tool.onMouseDown(makeMouseEvent({ snappedX: 50, snappedY: 50, screenX: 200, screenY: 200 }), ctx);
    tool.onMouseUp(makeMouseEvent({ screenX: 200, screenY: 200 }), ctx);

    // Point 3
    tool.onMouseDown(makeMouseEvent({ snappedX: 50, snappedY: 0, screenX: 200, screenY: 100 }), ctx);
    tool.onMouseUp(makeMouseEvent({ screenX: 200, screenY: 100 }), ctx);

    // Click near first point (within 8px)
    tool.onMouseDown(makeMouseEvent({ snappedX: 1, snappedY: 1, screenX: 103, screenY: 103 }), ctx);

    expect(addObject).toHaveBeenCalledTimes(1);
    const data = addObject.mock.calls[0][2];
    expect(data.closed).toBe(true);
    expect(data.path_data).toContain('Z');
  });

  it('less than 2 points on finalize = cancelled', () => {
    const addObject = vi.fn().mockResolvedValue(undefined);
    const ctx = makeToolContext({ addObject });

    // One point only
    tool.onMouseDown(makeMouseEvent({ snappedX: 0, snappedY: 0, screenX: 100, screenY: 100 }), ctx);
    tool.onMouseUp(makeMouseEvent({ screenX: 100, screenY: 100 }), ctx);

    tool.onKeyDown!(new KeyboardEvent('keydown', { key: 'Escape' }), ctx);

    expect(addObject).not.toHaveBeenCalled();
    expect(tool.getOverlay().type).toBe('none');
  });

  it('getOverlay returns pen-preview during drawing, none when idle', () => {
    const ctx = makeToolContext();

    expect(tool.getOverlay().type).toBe('none');

    tool.onMouseDown(makeMouseEvent({ snappedX: 0, snappedY: 0, screenX: 100, screenY: 100 }), ctx);
    tool.onMouseUp(makeMouseEvent({ screenX: 100, screenY: 100 }), ctx);

    expect(tool.getOverlay().type).toBe('pen-preview');

    tool.reset();
    expect(tool.getOverlay().type).toBe('none');
  });

  it('getCursor returns crosshair', () => {
    const ctx = makeToolContext();
    expect(tool.getCursor(ctx)).toBe('crosshair');
  });

  it('negligible drag does not create handles', () => {
    const ctx = makeToolContext();

    tool.onMouseDown(makeMouseEvent({ snappedX: 0, snappedY: 0, screenX: 400, screenY: 300 }), ctx);
    // Tiny drag — less than 0.5mm
    tool.onMouseMove(makeMouseEvent({ snappedX: 0.1, snappedY: 0.1, screenX: 401, screenY: 301 }), ctx);
    tool.onMouseUp(makeMouseEvent({ screenX: 401, screenY: 301 }), ctx);

    const overlay = tool.getOverlay();
    if (overlay.type === 'pen-preview') {
      expect(overlay.points[0].handleOut).toBeUndefined();
      expect(overlay.points[0].handleIn).toBeUndefined();
    }
  });

  describe('snapping', () => {
    const GRID_MM = 10;

    /** A pointer at this bed position, snapped to a 10 mm grid. */
    function pointerAt(x: number, y: number, vp = defaultVp): CanvasMouseEvent {
      const screen = worldToScreen({ x, y }, vp);
      return makeMouseEvent({
        screenX: screen.x, screenY: screen.y,
        worldX: x, worldY: y,
        snappedX: Math.round(x / GRID_MM) * GRID_MM,
        snappedY: Math.round(y / GRID_MM) * GRID_MM,
      });
    }

    function click(x: number, y: number, ctx: ToolContext) {
      tool.onMouseDown(pointerAt(x, y), ctx);
      tool.onMouseUp(pointerAt(x, y), ctx);
    }

    it('shows where the first point will land before the click', () => {
      const ctx = makeToolContext();
      tool.onMouseMove(pointerAt(13, 24), ctx);
      expect(tool.getOverlay()).toMatchObject({
        type: 'pen-preview', points: [], current: { x: 10, y: 20 }, snapped: true,
      });
      expect(ctx.requestRender).toHaveBeenCalled();
    });

    it('shows no marker when nothing pulls the point away from the pointer', () => {
      const ctx = makeToolContext();
      tool.onMouseMove(makeMouseEvent({ worldX: 13, worldY: 24, snappedX: 13, snappedY: 24 }), ctx);
      expect(tool.getOverlay().type).toBe('none');
    });

    it('takes the marker away when the pointer leaves the canvas', () => {
      const ctx = makeToolContext();
      tool.onMouseMove(pointerAt(13, 24), ctx);
      tool.onMouseLeave(ctx);
      expect(tool.getOverlay().type).toBe('none');
    });

    it('draws the next stretch to the snapped point, not to the pointer', () => {
      const ctx = makeToolContext();
      click(13, 24, ctx);
      tool.onMouseMove(pointerAt(37, 41), ctx);
      expect(tool.getOverlay()).toMatchObject({
        points: [{ anchor: { x: 10, y: 20 } }], current: { x: 40, y: 40 }, snapped: true,
      });
    });

    it('mirrors a pulled handle through the snapped point', () => {
      const ctx = makeToolContext();
      tool.onMouseDown(pointerAt(13, 24), ctx);
      tool.onMouseMove(pointerAt(31, 22), ctx);
      expect(tool.getOverlay()).toMatchObject({
        points: [{ anchor: { x: 10, y: 20 }, handleOut: { x: 30, y: 20 }, handleIn: { x: -10, y: 20 } }],
      });
    });

    it('closes the path when the pointer snaps onto the first point', () => {
      const addObject = vi.fn().mockResolvedValue(undefined);
      const ctx = makeToolContext({ addObject });
      click(10, 20, ctx);
      click(50, 20, ctx);
      click(50, 60, ctx);
      tool.onMouseMove(pointerAt(14, 23), ctx);
      expect(tool.getOverlay()).toMatchObject({ closed: true });
      click(14, 23, ctx);
      expect(addObject.mock.calls[0][2]).toMatchObject({ closed: true });
    });

    it('still finds the first point after the view is zoomed', () => {
      const addObject = vi.fn().mockResolvedValue(undefined);
      const ctx = makeToolContext({ addObject });
      click(10, 20, ctx);
      click(50, 20, ctx);
      click(50, 60, ctx);
      const zoomed = { ...defaultVp, zoom: 400, offset: { x: 30, y: 40 } };
      const near = worldToScreen({ x: 10, y: 20 }, zoomed);
      const world = screenToWorld({ x: near.x + 4, y: near.y }, zoomed);
      tool.onMouseDown(pointerAt(world.x, world.y, zoomed), makeToolContext({ addObject, vp: zoomed }));
      expect(addObject.mock.calls[0][2]).toMatchObject({ closed: true });
    });
  });
});
