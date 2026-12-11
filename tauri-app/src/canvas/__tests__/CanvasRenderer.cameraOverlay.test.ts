import { beforeEach, describe, expect, it, vi } from 'vitest';
import { CanvasRenderer } from '../CanvasRenderer';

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
});
