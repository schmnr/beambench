import { beforeEach, describe, expect, it, vi } from 'vitest';
import { CanvasRenderer, type RenderParams } from '../CanvasRenderer';
import { worldToScreen } from '../ViewportTransform';
import { makeLayer, makeProjectObject } from '../../test-utils/projectFixtures';

const drawOrder = vi.hoisted(() => [] as string[]);

vi.mock('../drawWorkspace', () => ({
  drawBed: vi.fn(() => drawOrder.push('bed')),
  drawGrid: vi.fn(() => drawOrder.push('grid')),
  drawOrigin: vi.fn(() => drawOrder.push('origin')),
  drawRulers: vi.fn(() => drawOrder.push('rulers')),
}));

class MockImage {
  onload: (() => void) | null = null;
  onerror: (() => void) | null = null;
  crossOrigin: string | null = null;
  complete = false;
  naturalWidth = 0;
  static instances: MockImage[] = [];

  constructor() {
    MockImage.instances.push(this);
  }

  set src(_value: string) {
    this.complete = true;
    this.naturalWidth = 1;
    this.onload?.();
  }
}

function mockContext(): CanvasRenderingContext2D {
  const target: Record<string, unknown> = {
    canvas: {},
    globalAlpha: 1,
    imageSmoothingEnabled: true,
  };
  const stack: Array<{ globalAlpha: number }> = [];
  return new Proxy(target, {
    get(obj, prop) {
      if (prop in obj) {
        return obj[prop as string];
      }
      if (prop === 'save') {
        return vi.fn(() => {
          stack.push({ globalAlpha: obj.globalAlpha as number });
        });
      }
      if (prop === 'restore') {
        return vi.fn(() => {
          const previous = stack.pop();
          if (previous) {
            obj.globalAlpha = previous.globalAlpha;
          }
        });
      }
      if (prop === 'drawImage') {
        return vi.fn(() => {
          obj.__alphaAtDraw = obj.globalAlpha;
          drawOrder.push('cameraOverlay');
        });
      }
      if (prop === 'strokeRect') {
        return vi.fn(() => drawOrder.push('cameraAdjustHandle'));
      }
      return vi.fn();
    },
    set(obj, prop, value) {
      obj[prop as string] = value;
      return true;
    },
  }) as unknown as CanvasRenderingContext2D;
}

describe('CanvasRenderer camera overlay', () => {
  beforeEach(() => {
    drawOrder.length = 0;
    MockImage.instances = [];
    vi.stubGlobal('Image', MockImage);
  });

  it('loads camera frames with anonymous CORS so canvas export remains readable', () => {
    const ctx = mockContext();
    const renderer = new CanvasRenderer(ctx);

    renderer.ensureCameraOverlayImage('frame-1', 'asset://frame-1.png');

    expect(MockImage.instances[0]?.crossOrigin).toBe('anonymous');
  });

  it('draws the camera still between grid and origin using configured opacity', () => {
    const ctx = mockContext();
    const renderer = new CanvasRenderer(ctx);
    renderer.ensureCameraOverlayImage('frame-1', 'asset://frame-1.png');

    renderer.renderBaseScene({
      workspace: { bed_width_mm: 300, bed_height_mm: 200, origin: 'top_left' },
      objects: [],
      layers: [],
      selectedObjectIds: [],
      vp: {
        offset: { x: 0, y: 0 },
        zoom: 100,
        canvasWidth: 800,
        canvasHeight: 600,
      },
      gridVisible: true,
      gridSpacingMm: 10,
      toolOverlay: { type: 'none' },
      cameraOverlay: {
        frameHandleId: 'frame-1',
        sourceWidthPx: 100,
        sourceHeightPx: 80,
        widthPx: 100,
        heightPx: 80,
        transform: {
          scale: 0.5,
          rotation_deg: 0,
          translation_x: 20,
          translation_y: 30,
        },
        opacity: 0.35,
      },
    });

    expect(drawOrder).toEqual(['bed', 'grid', 'cameraOverlay', 'origin', 'rulers']);
    expect((ctx as unknown as { __alphaAtDraw: number }).__alphaAtDraw).toBeCloseTo(0.35);
    expect(ctx.globalAlpha).toBe(1);
  });

  it('keeps drawing the old picture until the new one has loaded', () => {
    const ctx = mockContext();
    const renderer = new CanvasRenderer(ctx);
    const draw = (frameHandleId: string | null) => {
      drawOrder.length = 0;
      renderer.renderBaseScene({
        workspace: { bed_width_mm: 300, bed_height_mm: 200, origin: 'top_left' },
        objects: [], layers: [], selectedObjectIds: [],
        vp: { offset: { x: 0, y: 0 }, zoom: 100, canvasWidth: 800, canvasHeight: 600 },
        gridVisible: false, gridSpacingMm: 10, toolOverlay: { type: 'none' },
        cameraOverlay: frameHandleId === null ? null : {
          frameHandleId, sourceWidthPx: 100, sourceHeightPx: 80, widthPx: 100, heightPx: 80,
          transform: { scale: 0.5, rotation_deg: 0, translation_x: 20, translation_y: 30 }, opacity: 0.35,
        },
      });
      return drawOrder.includes('cameraOverlay');
    };
    renderer.ensureCameraOverlayImage('frame-1', 'asset://frame-1.png');
    expect(draw('frame-1')).toBe(true);
    expect(renderer.paintedCameraFrameId).toBe('frame-1');
    // The next picture is known but its file has not loaded yet.
    expect(draw('frame-2')).toBe(true);
    expect(renderer.paintedCameraFrameId).toBe('frame-1');
    // Hiding the overlay lets go of the old picture.
    expect(draw(null)).toBe(false);
    expect(renderer.paintedCameraFrameId).toBeNull();
    expect(draw('frame-2')).toBe(false);
    renderer.ensureCameraOverlayImage('frame-2', 'asset://frame-2.png');
    expect(draw('frame-2')).toBe(true);
    expect(renderer.paintedCameraFrameId).toBe('frame-2');
  });

  it('rebuilds the corrected picture when the fisheye lens changes', () => {
    const renderer = new CanvasRenderer(mockContext());
    renderer.ensureCameraOverlayImage('frame-1', 'asset://frame-1.png');
    const realCreate = document.createElement.bind(document);
    let correctedCanvases = 0;
    vi.spyOn(document, 'createElement').mockImplementation((tag: string) => {
      if (tag === 'canvas') {
        correctedCanvases += 1;
        return { width: 0, height: 0, getContext: () => mockContext() } as unknown as HTMLCanvasElement;
      }
      return realCreate(tag);
    });
    const render = (k1: number, kind: 'fisheye' | 'pinhole') => renderer.renderBaseScene({
      workspace: { bed_width_mm: 300, bed_height_mm: 200, origin: 'top_left' },
      objects: [],
      layers: [],
      selectedObjectIds: [],
      vp: { offset: { x: 0, y: 0 }, zoom: 100, canvasWidth: 800, canvasHeight: 600 },
      gridVisible: false,
      gridSpacingMm: 10,
      toolOverlay: { type: 'none' },
      cameraOverlay: {
        frameHandleId: 'frame-1',
        sourceWidthPx: 100,
        sourceHeightPx: 80,
        widthPx: 100,
        heightPx: 80,
        transform: { scale: 0.5, rotation_deg: 0, translation_x: 20, translation_y: 30 },
        opacity: 0.5,
        imageWarp: {
          output_width_px: 100,
          output_height_px: 80,
          homography: [1, 0, 0, 0, 1, 0, 0, 0, 1],
          radial_coefficient: 0,
          ...(kind === 'fisheye'
            ? { fisheye_lens: { focal_px: [50, 50], center_px: [50, 40], distortion: [k1, 0, 0, 0] } }
            : { pinhole_lens: { focal_px: [50, 50], center_px: [50, 40], distortion: [k1, 0, 0, 0, 0] } }),
        },
      },
    } as never);
    try {
      render(0.02, 'fisheye');
      const first = correctedCanvases;
      expect(first).toBeGreaterThan(0);
      render(0.02, 'fisheye');
      expect(correctedCanvases).toBe(first);
      render(0.05, 'fisheye');
      expect(correctedCanvases).toBeGreaterThan(first);
      const second = correctedCanvases;
      render(0.05, 'pinhole');
      expect(correctedCanvases).toBeGreaterThan(second);
    } finally {
      vi.restoreAllMocks();
    }
  });

  it('leaves the origin cross off when the machine has no home corner', () => {
    const renderer = new CanvasRenderer(mockContext());

    renderer.renderBaseScene({
      workspace: { bed_width_mm: 110, bed_height_mm: 110, origin: 'top_left' },
      objects: [],
      layers: [],
      selectedObjectIds: [],
      vp: { offset: { x: 0, y: 0 }, zoom: 100, canvasWidth: 800, canvasHeight: 600 },
      gridVisible: true,
      gridSpacingMm: 10,
      showOrigin: false,
      toolOverlay: { type: 'none' },
    });

    expect(drawOrder).toEqual(['bed', 'grid', 'rulers']);
  });

  it('draws camera adjustment handles as tool overlay content', () => {
    const ctx = mockContext();
    const renderer = new CanvasRenderer(ctx);

    renderer.renderToolOverlay({
      workspace: { bed_width_mm: 300, bed_height_mm: 200, origin: 'top_left' },
      objects: [],
      layers: [],
      selectedObjectIds: [],
      vp: {
        offset: { x: 0, y: 0 },
        zoom: 100,
        canvasWidth: 800,
        canvasHeight: 600,
      },
      gridVisible: true,
      gridSpacingMm: 10,
      toolOverlay: {
        type: 'camera-overlay-adjust',
        widthPx: 100,
        heightPx: 80,
        transform: {
          scale: 0.5,
          rotation_deg: 0,
          translation_x: 20,
          translation_y: 30,
        },
      },
    });

    expect(drawOrder.filter((item) => item === 'cameraAdjustHandle')).toHaveLength(4);
  });
  describe('measured area outline', () => {
    function recordingContext() {
      const calls: Array<{ name: string; args: unknown[]; dash: number[] }> = [];
      let dash: number[] = [];
      const ctx = new Proxy({ canvas: {}, globalAlpha: 1 } as Record<string, unknown>, {
        get(obj, prop) {
          if (prop in obj) return obj[prop as string];
          if (prop === 'setLineDash') return (next: number[]) => { dash = next; };
          return (...args: unknown[]) => { calls.push({ name: String(prop), args, dash }); };
        },
        set(obj, prop, value) {
          obj[prop as string] = value;
          return true;
        },
      }) as unknown as CanvasRenderingContext2D;
      return { ctx, calls };
    }

    const vp = { offset: { x: 150, y: 100 }, zoom: 100, canvasWidth: 800, canvasHeight: 600 };
    const base = (workspace: RenderParams['workspace']): RenderParams => ({
      workspace,
      objects: [],
      layers: [],
      selectedObjectIds: [],
      vp,
      gridVisible: false,
      gridSpacingMm: 10,
      toolOverlay: { type: 'none' },
    });
    const dashedRects = (calls: ReturnType<typeof recordingContext>['calls']) =>
      calls.filter((call) => call.name === 'strokeRect' && call.dash.length > 0);

    it('outlines the measured area on the canvas only while the result is shown', () => {
      const workspace = { bed_width_mm: 300, bed_height_mm: 200, origin: 'top_left' as const };
      const shown = recordingContext();
      new CanvasRenderer(shown.ctx).renderBaseScene({
        ...base(workspace),
        cameraMeasuredArea: { areaMm: [20, 30, 100, 50] },
      });
      const topLeft = worldToScreen({ x: 20, y: 30 }, vp);
      const bottomRight = worldToScreen({ x: 120, y: 80 }, vp);
      const rects = dashedRects(shown.calls);
      expect(rects).toHaveLength(1);
      const [x, y, w, h] = rects[0].args as number[];
      expect(x).toBeCloseTo(topLeft.x);
      expect(y).toBeCloseTo(topLeft.y);
      expect(w).toBeCloseTo(bottomRight.x - topLeft.x);
      expect(h).toBeCloseTo(bottomRight.y - topLeft.y);

      const hidden = recordingContext();
      new CanvasRenderer(hidden.ctx).renderBaseScene({ ...base(workspace), cameraMeasuredArea: null });
      expect(dashedRects(hidden.calls)).toHaveLength(0);
    });

    it('centres a field-sized measured area on the work area like the camera overlay', () => {
      // A galvo laser measures in its 170 mm field; the canvas centres the field on the work area.
      const workspace = { bed_width_mm: 400, bed_height_mm: 300, origin: 'top_left' as const };
      const recorded = recordingContext();
      new CanvasRenderer(recorded.ctx).renderBaseScene({
        ...base(workspace),
        cameraMeasuredArea: { areaMm: [10, 10, 100, 100], centeredBedMm: [170, 170] },
      });
      const topLeft = worldToScreen({ x: 10 + 115, y: 10 + 65 }, vp);
      const bottomRight = worldToScreen({ x: 110 + 115, y: 110 + 65 }, vp);
      const [x, y, w, h] = dashedRects(recorded.calls)[0].args as number[];
      expect(x).toBeCloseTo(topLeft.x);
      expect(y).toBeCloseTo(topLeft.y);
      expect(w).toBeCloseTo(bottomRight.x - topLeft.x);
      expect(h).toBeCloseTo(bottomRight.y - topLeft.y);
    });

    it('redraws the whole scene when the measured area goes away', () => {
      const workspace = { bed_width_mm: 300, bed_height_mm: 200, origin: 'top_left' as const };
      const recorded = recordingContext();
      const renderer = new CanvasRenderer(recorded.ctx);
      const layers = [makeLayer()];
      renderer.renderBaseScene({
        ...base(workspace), layers, objects: [makeProjectObject()],
        cameraMeasuredArea: { areaMm: [20, 30, 100, 50] },
      });
      recorded.calls.length = 0;
      // A moved object alone would only repaint its own small area and leave the outline behind.
      const moved = makeProjectObject({
        transform: { a: 1, b: 0, c: 0, d: 1, tx: 5, ty: 0 },
        bounds: { min: { x: 5, y: 0 }, max: { x: 15, y: 10 } },
      });
      renderer.renderBaseScene({ ...base(workspace), layers, objects: [moved], cameraMeasuredArea: null });
      expect(recorded.calls.some((call) => call.name === 'clip')).toBe(false);
      expect(dashedRects(recorded.calls)).toHaveLength(0);
    });
  });
});
