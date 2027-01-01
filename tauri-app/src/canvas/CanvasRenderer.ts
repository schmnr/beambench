import { imageRasterSettings } from '../types/rasterSettings';
import { applyCameraTone, isNeutralCameraTone } from './cameraTone';
import type { Workspace, ProjectObject, Layer, Point2D } from '../types/project';
import { worldToScreen, pxPerMm, type ViewportParams } from './ViewportTransform';
import type { EditablePath, NodeId, NodeSelectionTarget } from '../types/vector';
import type { PreviewData } from '../types/preview';
import type { CanvasMarkerTone, CanvasTheme } from './constants';
import { DARK_THEME } from './constants';
import type { PreviewState } from '../stores/previewStore';
import { drawBed, drawGrid, drawOrigin, drawRulers } from './drawWorkspace';
import { drawLaserPositionMarker } from './drawLaserMarker';
import { cylinderBandSignature, drawCylinderBand, type CylinderBand } from './drawCylinderBand';
import { roundRectPath } from './roundRectPath';
import {
  applyTransform,
  appendObjectScreenFillPath,
  barcodeRequest,
  buildObjectScreenMaskPath,
  drawObject,
  drawRasterImage,
  drawEditableVectorPath,
  getPathSubpathRenderStates,
  getVectorPathCommandCountForObject,
  getVectorPathRenderInfoForObject,
  supportsTransformedPath2DFastPath,
  type PathCommand,
  type RasterMaskRenderContext,
} from './drawObjects';
import {
  drawSelectionHighlight,
  drawRubberBand,
  drawLasso,
  drawShapePreview,
  drawNodeHandles,
  drawHoveredSegment,
  drawMeasureLine,
  drawPolygonPreview,
  drawStarPreview,
  drawPenPreview,
  drawTrimPreview,
  drawTabMarkers,
  drawRadiusCornerMarkers,
  drawStartPointOverlay,
  drawMeshDeformOverlay,
} from './drawSelection';
import {
  drawVectorPreview,
  drawRasterPreview,
  drawTravelPreview,
  drawFramePreview,
} from './drawPreview';
import { previewViewportForWorkspace } from './previewViewport';
import { PreviewBitmapCache } from './previewBitmapCache';
import { isObjectVisibleInLayerStack, sortObjectsForLayerStack } from './layerStack';
export { sortObjectsForLayerStack } from './layerStack';
import { useNotificationStore } from '../stores/notificationStore';
import i18n from '../i18n';
import { getCachedTransformedBoundsWorld } from './transformedBounds';
import { measureCanvasPerf } from './canvasPerf';
import { lengthUnitLabel, mmToDisplay, roundDisplayLength } from '../utils/lengthUnits';
import { layerFillOpacity, layerUsesFilledAppearance } from '../utils/layerAppearance';
import {
  mapMeshDeformPoint,
  type MeshDeformPreviewObject,
} from './meshDeformPreview';
import {
  CAMERA_OVERLAY_HANDLE_SIZE_PX,
  drawCorrectedCameraImage,
  cameraOverlayScreenHandleGeometry,
  cameraOverlayCanvasTransform,
  cameraBedOffset,
  type CameraOverlayRenderParams,
} from './cameraOverlay';
import type {
  MeasurementDragMetrics,
  MeasurementPending,
  MeasurementResult,
  MeasurementSegmentMetrics,
} from './measurement';

export type ToolOverlay =
  | { type: 'none' }
  | {
      type: 'rubber-band';
      startScreen: Point2D;
      endScreen: Point2D;
      crossing?: boolean;
      candidateObjectIds?: string[];
      selectionMode?: 'replace' | 'add' | 'toggle' | 'remove';
    }
  | {
      type: 'selection-feedback';
      objectId: string;
      cursorScreen: Point2D;
      label: string;
      color: string;
    }
  | { type: 'text-box-preview'; startWorld: Point2D; endWorld: Point2D }
  | {
      type: 'shape-preview';
      // World coordinates, converted at draw time with the CURRENT viewport
      // so zooming/panning mid-draw keeps the preview at true size.
      startWorld: Point2D;
      endWorld: Point2D;
      kind: 'rectangle' | 'ellipse' | 'polygon' | 'star';
      sides?: number;
      bulge?: number;
      ratio?: number;
      ratio2?: number;
      dualRadius?: boolean;
      cornerRadius?: number;
    }
  | {
      type: 'node-edit';
      paths: EditablePath[];
      selectedTargets: NodeSelectionTarget[];
      primaryTarget: NodeSelectionTarget | null;
      nodeToWorld?: (pos: { x: number; y: number }) => { x: number; y: number };
      objectId?: string;
      suspendPreview?: boolean;
      hoveredSegment?: { nodeId: NodeId; t: number } | null;
      hoveredEndpoint?: NodeId | null;
      joinTargetNodeId?: NodeId | null;
      selectionRect?: { startScreen: Point2D; endScreen: Point2D; crossing?: boolean } | null;
      selectionLasso?: { points: Point2D[] } | null;
    }
  | { type: 'snap-guides'; guides: { axis: 'x' | 'y'; value: number }[] }
  | { type: 'ruler-guide-preview'; axis: 'horizontal' | 'vertical'; value: number }
  | {
      type: 'offset-preview';
      paths: { points: Point2D[]; closed: boolean }[];
      translation?: Point2D | null;
    }
  | {
      type: 'measure-line';
      startScreen: Point2D;
      endScreen: Point2D;
      distanceMm: number;
      angleDeg: number;
    }
  | {
      type: 'measure-inspection';
      hoverObjectId?: string;
      hoverSegment?: MeasurementSegmentMetrics | null;
      draft?: MeasurementDragMetrics | null;
      result?: MeasurementResult | null;
      pending?: MeasurementPending | null;
    }
  | { type: 'trim-preview'; segmentScreenPoints: Point2D[] }
  | {
      type: 'pen-preview';
      /** Bed positions, so the path stays put when the view changes. */
      points: { anchor: Point2D; handleIn?: Point2D; handleOut?: Point2D }[];
      /** Where the next point would land. */
      current: Point2D;
      /** Snapping moved that point away from the pointer, so it needs a marker. */
      snapped: boolean;
      dragging: boolean;
      closed: boolean;
    }
  | {
      type: 'tab-markers';
      objectId: string;
      markers: { worldX: number; worldY: number; hovered: boolean }[];
    }
  | {
      type: 'radius-corners';
      objectId: string;
      markers: { worldX: number; worldY: number; hovered: boolean; alreadyFilleted: boolean }[];
    }
  | {
      type: 'start-point-pick';
      vertices: {
        worldX: number;
        worldY: number;
        isStart: boolean;
        subpathIndex: number;
        vertexIndex: number;
        subpathClosed: boolean;
      }[];
      subpathArrows: Array<{
        subpathIndex: number;
        fromX: number;
        fromY: number;
        toX: number;
        toY: number;
        isCustom: boolean;
      }>;
      hoveredIndex: number | null;
    }
  | {
      type: 'mesh-deform';
      gridSize: number;
      sourceBounds?: import('../types/project').Bounds;
      previewActive?: boolean;
      previewObjects?: MeshDeformPreviewObject[];
      handles: {
        worldX: number;
        worldY: number;
        active?: boolean;
        hovered?: boolean;
      }[];
    }
  | {
      type: 'camera-overlay-adjust';
      widthPx: number;
      heightPx: number;
      transform: CameraOverlayRenderParams['transform'];
    };

export interface RenderParams {
  workspace: Workspace;
  objects: ProjectObject[];
  layers: Layer[];
  selectedObjectIds: string[];
  vp: ViewportParams;
  gridVisible: boolean;
  gridSpacingMm: number;
  /** False for machines with no home corner, such as a galvo. */
  showOrigin?: boolean;
  /** True when rulers and grid count from the middle of the bed, as on a galvo. */
  centeredCoordinates?: boolean;
  toolOverlay: ToolOverlay;
  previewData?: PreviewData | null;
  showPreview?: boolean;
  previewState?: PreviewState;
  cameraOverlay?: CameraOverlayRenderParams | null;
  /**
   * The area a camera pattern line-up measured, outlined while its result is
   * shown. `areaMm` is x, y, width, height in the alignment's own frame; with
   * `centeredBedMm` that is a field centred on the work area, as for the camera picture.
   */
  cameraMeasuredArea?: {
    areaMm: [number, number, number, number];
    centeredBedMm?: [number, number] | null;
  } | null;
  /** The usable width for cylinder correction on a galvo laser, while it is on. */
  cylinderBand?: CylinderBand | null;
  previewManualRefreshRequired?: boolean;
  theme?: CanvasTheme;
  antialiasing?: boolean;
  filledRendering?: boolean;
  maskVisibility?: number;
  /** Use each layer's operation to choose wireframe/filled rendering (Design workspace). */
  useLayerAppearance?: boolean;
  /** Current group-isolation root. Outside geometry is visually de-emphasized. */
  selectionIsolationObjectId?: string | null;
  showLastPosition?: boolean;
  laserPosition?: Point2D | null;
  /** Machine-state colour of the laser position marker (mockup: ring, dot, ticks, glow while running). */
  laserMarkerTone?: CanvasMarkerTone;
  /** Object ID to skip rendering (e.g. text being edited inline) */
  skipObjectId?: string | null;
  /** Always-visible tab markers for objects with tabs (filtered to exclude active tool target) */
  persistentTabMarkers?: { worldX: number; worldY: number }[];
  /** Display unit for rulers and measurement overlays */
  displayUnit?: 'mm' | 'inches';
  /** Transform locks for hiding handles */
  transformLocks?: import('../types/project').TransformLocks;
  /** M4: layer id to briefly highlight ("Flash content"). Tints all objects on that layer
   *  with a gold outline. Selection state is untouched. */
  flashedLayerId?: string | null;
  /** Transient interaction state used for gesture-time proxy rendering. */
  interactionState?: CanvasInteractionState;
}

export interface CanvasInteractionState {
  active: boolean;
  kind: 'none' | 'object-drag' | 'pan' | 'zoom';
  objectIds?: string[];
}

function drawSelectionFeedback(
  ctx: CanvasRenderingContext2D,
  overlay: Extract<ToolOverlay, { type: 'selection-feedback' }>,
  objects: ProjectObject[],
  vp: ViewportParams,
  selectedObjectIds: string[],
): void {
  const object = objects.find((candidate) => candidate.id === overlay.objectId);
  if (!object) return;
  ctx.save();
  // A selected object already has its own outline.
  if (!selectedObjectIds.includes(object.id)) {
    const bounds = getCachedTransformedBoundsWorld(object);
    const topLeft = worldToScreen(bounds.min, vp);
    const bottomRight = worldToScreen(bounds.max, vp);
    ctx.strokeStyle = overlay.color;
    ctx.lineWidth = 2;
    ctx.setLineDash([5, 3]);
    ctx.strokeRect(topLeft.x, topLeft.y, bottomRight.x - topLeft.x, bottomRight.y - topLeft.y);
    ctx.setLineDash([]);
  }

  ctx.font = '500 11px system-ui, -apple-system, sans-serif';
  const labelWidth = Math.min(220, Math.ceil(ctx.measureText(overlay.label).width) + 30);
  const x = Math.min(ctx.canvas.width - labelWidth - 8, overlay.cursorScreen.x + 12);
  const y = Math.max(8, overlay.cursorScreen.y - 32);
  ctx.fillStyle = 'rgba(12, 16, 20, 0.94)';
  ctx.beginPath();
  roundRectPath(ctx, x, y, labelWidth, 24, 6);
  ctx.fill();
  ctx.fillStyle = overlay.color;
  ctx.beginPath();
  ctx.arc(x + 11, y + 12, 4, 0, Math.PI * 2);
  ctx.fill();
  ctx.fillStyle = '#e5e7eb';
  ctx.fillText(overlay.label, x + 21, y + 16, labelWidth - 27);
  ctx.restore();
}

function drawRubberBandCandidates(
  ctx: CanvasRenderingContext2D,
  overlay: Extract<ToolOverlay, { type: 'rubber-band' }>,
  objects: ProjectObject[],
  vp: ViewportParams,
  theme: CanvasTheme,
): void {
  const ids = overlay.candidateObjectIds ?? [];
  if (ids.length === 0) return;
  const byId = new Map(objects.map((object) => [object.id, object]));
  ctx.save();
  // A window selection uses the canvas accent; a crossing selection keeps its own green.
  ctx.strokeStyle = overlay.crossing ? '#34d399' : theme.rubberBandStroke;
  ctx.fillStyle = overlay.crossing ? 'rgba(52, 211, 153, 0.08)' : theme.rubberBandFill;
  ctx.lineWidth = 1.25;
  for (const id of ids) {
    const object = byId.get(id);
    if (!object) continue;
    const bounds = getCachedTransformedBoundsWorld(object);
    const topLeft = worldToScreen(bounds.min, vp);
    const bottomRight = worldToScreen(bounds.max, vp);
    ctx.fillRect(topLeft.x, topLeft.y, bottomRight.x - topLeft.x, bottomRight.y - topLeft.y);
    ctx.strokeRect(topLeft.x, topLeft.y, bottomRight.x - topLeft.x, bottomRight.y - topLeft.y);
  }
  const mode = i18n.t(`selection.mode_${overlay.selectionMode ?? 'replace'}`);
  const label = i18n.t('selection.marquee_count', { count: ids.length, mode });
  ctx.font = '600 11px system-ui, -apple-system, sans-serif';
  const width = Math.ceil(ctx.measureText(label).width) + 18;
  const x = Math.min(ctx.canvas.width - width - 8, overlay.endScreen.x + 10);
  const y = Math.min(ctx.canvas.height - 29, overlay.endScreen.y + 10);
  ctx.fillStyle = 'rgba(12, 16, 20, 0.94)';
  ctx.beginPath();
  roundRectPath(ctx, x, y, width, 23, 6);
  ctx.fill();
  ctx.fillStyle = '#e5e7eb';
  ctx.fillText(label, x + 9, y + 15);
  ctx.restore();
}

function drawSelectionIsolationSpotlight(
  ctx: CanvasRenderingContext2D,
  objectId: string | null | undefined,
  objects: ProjectObject[],
  vp: ViewportParams,
): void {
  if (!objectId) return;
  const object = objects.find((candidate) => candidate.id === objectId);
  if (!object) return;
  const bounds = getCachedTransformedBoundsWorld(object);
  const topLeft = worldToScreen(bounds.min, vp);
  const bottomRight = worldToScreen(bounds.max, vp);
  const left = Math.max(0, topLeft.x);
  const top = Math.max(0, topLeft.y);
  const right = Math.min(vp.canvasWidth, bottomRight.x);
  const bottom = Math.min(vp.canvasHeight, bottomRight.y);
  ctx.save();
  ctx.fillStyle = 'rgba(4, 8, 12, 0.38)';
  ctx.fillRect(0, 0, vp.canvasWidth, Math.max(0, top));
  ctx.fillRect(0, bottom, vp.canvasWidth, Math.max(0, vp.canvasHeight - bottom));
  ctx.fillRect(0, top, Math.max(0, left), Math.max(0, bottom - top));
  ctx.fillRect(right, top, Math.max(0, vp.canvasWidth - right), Math.max(0, bottom - top));
  ctx.strokeStyle = 'rgba(34, 211, 238, 0.72)';
  ctx.lineWidth = 1.5;
  ctx.setLineDash([6, 4]);
  ctx.strokeRect(left, top, right - left, bottom - top);
  ctx.restore();
}

function drawTextBoxPreview(
  ctx: CanvasRenderingContext2D,
  overlay: Extract<ToolOverlay, { type: 'text-box-preview' }>,
  vp: ViewportParams,
  displayUnit: 'mm' | 'inches',
): void {
  const start = worldToScreen(overlay.startWorld, vp);
  const end = worldToScreen(overlay.endWorld, vp);
  const left = Math.min(start.x, end.x);
  const top = Math.min(start.y, end.y);
  const width = Math.abs(end.x - start.x);
  const height = Math.abs(end.y - start.y);

  ctx.save();
  ctx.strokeStyle = 'rgba(45, 212, 222, 0.95)';
  ctx.fillStyle = 'rgba(45, 212, 222, 0.07)';
  ctx.lineWidth = 1;
  ctx.setLineDash([5, 4]);
  ctx.fillRect(left, top, width, height);
  ctx.strokeRect(left + 0.5, top + 0.5, Math.max(0, width - 1), Math.max(0, height - 1));

  // Keep the live dimensions attached to the gesture so Box mode feels
  // like drawing a shape, rather than revealing its size after release.
  const widthMm = Math.abs(overlay.endWorld.x - overlay.startWorld.x);
  const heightMm = Math.abs(overlay.endWorld.y - overlay.startWorld.y);
  const label = `${roundDisplayLength(mmToDisplay(widthMm, displayUnit), displayUnit)} × ${roundDisplayLength(mmToDisplay(heightMm, displayUnit), displayUnit)} ${lengthUnitLabel(displayUnit)}`;
  ctx.font = '500 11px system-ui, sans-serif';
  const labelWidth = ctx.measureText(label).width;
  const badgeWidth = labelWidth + 12;
  const badgeHeight = 20;
  const badgeX = Math.max(4, Math.min(left, vp.canvasWidth - badgeWidth - 4));
  const badgeY = top >= badgeHeight + 8
    ? top - badgeHeight - 5
    : Math.min(top + 6, vp.canvasHeight - badgeHeight - 4);
  ctx.setLineDash([]);
  ctx.fillStyle = 'rgba(15, 23, 42, 0.9)';
  ctx.beginPath();
  roundRectPath(ctx, badgeX, badgeY, badgeWidth, badgeHeight, 4);
  ctx.fill();
  ctx.fillStyle = '#ffffff';
  ctx.textAlign = 'left';
  ctx.textBaseline = 'middle';
  ctx.fillText(label, badgeX + 6, badgeY + badgeHeight / 2);
  ctx.restore();
}

// Default layer colors for preview rendering
const DEFAULT_LAYER_COLORS = [
  '#ff6b6b',
  '#ffa94d',
  '#ffd43b',
  '#69db7c',
  '#4dabf7',
  '#9775fa',
  '#f783ac',
  '#20c997',
];

/**
 * Cached raster image. During load this is the raw `HTMLImageElement`.
 * After load it is replaced with a pre-grayscaled `HTMLCanvasElement` used
 * as the stable source for the main canvas's layer-colored burn tint. This
 * avoids runtime `ctx.filter`, which has been flaky on some WebKit builds.
 */
export type CachedRasterImage = HTMLImageElement | HTMLCanvasElement;

type VectorProxyBitmap = HTMLCanvasElement;

type VectorProxyEntry = {
  bitmap: VectorProxyBitmap;
  tier: number;
};

type ScreenRect = {
  minX: number;
  minY: number;
  maxX: number;
  maxY: number;
};

type BaseSceneObjectSnapshot = {
  rect: ScreenRect;
  dataRef: ProjectObject['data'];
  layerId: string;
  zIndex: number;
};

const HEAVY_VECTOR_COMMAND_THRESHOLD = 5000;
const VECTOR_PROXY_CACHE_LIMIT = 128;
const VECTOR_PROXY_PIXEL_BYTES = 32 * 1024 * 1024;

function bitmapBytes({ bitmap }: VectorProxyEntry): number {
  return bitmap.width * bitmap.height * 4;
}
const VECTOR_PROXY_MIN_TIER = 512;
const VECTOR_PROXY_MAX_TIER = 2048;
const VIEWPORT_CULL_MARGIN_PX = 48;
const BASE_DIRTY_RECT_PADDING_PX = 24;
const MEASURE_OBJECT_STROKE = '#22c55e';
const MEASURE_SEGMENT_STROKE = '#a855f7';
// The camera pattern line-up's measured area: unlike selection blue or measure green.
const CAMERA_MEASURED_AREA_STROKE = '#f59e0b';

export class CanvasRenderer {
  private ctx: CanvasRenderingContext2D;
  private imageCache: Map<string, CachedRasterImage> = new Map();
  private imageErrorCache: Map<string, string> = new Map();
  barcodePathCache: Map<string, string> = new Map();
  barcodeErrorCache: Map<string, string> = new Map();
  /** The request each cached barcode answered. */
  private barcodeRequests: Map<string, string> = new Map();
  private barcodeLoading: Set<string> = new Set();
  private vectorProxyBytes = 0;
  private frameProxyBytes = 0;
  private readonly frameProxies = new Set<string>();

  private beginProxyFrame(): void {
    this.frameProxyBytes = 0;
    this.frameProxies.clear();
  }
  private vectorProxyCache: Map<string, VectorProxyEntry> = new Map();
  private cameraOverlayImageCache: Map<string, HTMLImageElement> = new Map();
  private cameraOverlayImageErrorCache: Map<string, string> = new Map();
  private cameraOverlayToneCache: {
    source: HTMLImageElement | HTMLCanvasElement;
    exposure: number;
    shadows: number;
    canvas: HTMLCanvasElement | null;
  } | null = null;
  private cameraOverlayWarpCache: Map<string, HTMLCanvasElement> = new Map();
  /** The camera picture drawn last. It stays on screen until its replacement has loaded. */
  private lastCameraOverlay: { image: HTMLImageElement; overlay: CameraOverlayRenderParams } | null = null;
  private vectorPathIds: WeakMap<PathCommand[], number> = new WeakMap();
  private nextVectorPathId = 1;
  private renderCallback: (() => void) | null = null;
  private lastBaseSceneSignature: string | null = null;
  private lastBaseObjectSnapshots: Map<string, BaseSceneObjectSnapshot> = new Map();
  /** Cache of decoded processed-raster preview bitmaps + burned-mask
   *  offscreens for animation. Cleared on plan rebuild. */
  readonly previewBitmapCache: PreviewBitmapCache = new PreviewBitmapCache();

  constructor(ctx: CanvasRenderingContext2D) {
    this.ctx = ctx;
    // Re-trigger a render when a preview bitmap finishes decoding.
    this.previewBitmapCache.setOnLoad(() => this.renderCallback?.());
  }

  /** Supply paths already generated by the host before a single offscreen paint. */
  preloadBarcode(obj: ProjectObject, path: string): void {
    if (obj.data.type !== 'barcode') return;
    const { cacheKey, request } = barcodeRequest({ ...obj, data: obj.data });
    this.barcodePathCache.set(cacheKey, path);
    this.barcodeRequests.set(cacheKey, request);
  }

  /** Resolve after the image has been decoded and converted by the normal renderer. */
  async preloadImages(images: Record<string, string>, camera?: { id: string; url: string }): Promise<void> {
    const pending: Promise<void>[] = [];
    for (const [key, url] of Object.entries(images)) {
      this.ensureImage(key, url);
      const image = this.imageCache.get(key);
      if (image instanceof HTMLImageElement) pending.push(image.decode());
    }
    if (camera) {
      this.ensureCameraOverlayImage(camera.id, camera.url);
      const image = this.cameraOverlayImageCache.get(camera.id);
      if (image) pending.push(image.decode());
    }
    await Promise.all(pending);
    // decode() can settle before the load handler updates the grayscale cache.
    for (const key of Object.keys(images)) {
      const image = this.imageCache.get(key);
      if (image instanceof HTMLImageElement) this.imageCache.set(key, buildGrayscaleCanvas(image) ?? image);
    }
  }

  setRenderCallback(cb: () => void): void {
    this.renderCallback = cb;
  }

  /** Revoke blob URLs + drop cached bitmaps and burned masks. Called
   *  from Canvas.tsx whenever previewData changes (new plan build). */
  clearPreviewBitmapCache(): void {
    this.previewBitmapCache.clear();
  }

  /** Release all transient resources. Called from Canvas.tsx's
   *  renderer useEffect cleanup. */
  dispose(): void {
    this.clearImageCache();
    this.barcodePathCache.clear();
    this.barcodeErrorCache.clear();
    this.barcodeRequests.clear();
    this.barcodeLoading.clear();
    for (const { bitmap } of this.vectorProxyCache.values()) bitmap.width = 0;
    this.vectorProxyCache.clear();
    this.beginProxyFrame();
    this.vectorProxyBytes = 0;
    this.clearCameraOverlayImageCache();
    this.lastBaseSceneSignature = null;
    this.lastBaseObjectSnapshots.clear();
    this.previewBitmapCache.clear();
  }

  clearImageCache(): void {
    this.imageCache.clear();
    this.imageErrorCache.clear();
  }

  clearCameraOverlayImageCache(): void {
    this.cameraOverlayImageCache.clear();
    this.cameraOverlayImageErrorCache.clear();
    this.cameraOverlayWarpCache.clear();
    this.lastCameraOverlay = null;
  }

  /** A backing-store resize clears the bitmap outside the renderer. */
  invalidateBaseScene(): void {
    this.lastBaseSceneSignature = null;
    this.lastBaseObjectSnapshots.clear();
  }

  markImageLoadError(assetKey: string, error: string): void {
    this.imageCache.delete(assetKey);
    this.imageErrorCache.set(assetKey, error);
  }

  clearImageLoadError(assetKey: string): void {
    this.imageErrorCache.delete(assetKey);
  }

  /**
   * Ensure an image is loaded for the given asset key. The cached entry is
   * upgraded from an `HTMLImageElement` (during load) to a pre-grayscaled
   * `HTMLCanvasElement` once the source image finishes decoding. Layer-color
   * tint variants are cached lazily by the object renderer.
   */
  ensureImage(assetKey: string, blobUrl: string): void {
    if (this.imageCache.has(assetKey)) return;

    const img = new Image();
    img.onload = () => {
      const gray = buildGrayscaleCanvas(img);
      if (gray) {
        this.imageCache.set(assetKey, gray);
      }
      this.imageErrorCache.delete(assetKey);
      this.renderCallback?.();
    };
    img.onerror = () => {
      this.imageCache.delete(assetKey);
      this.imageErrorCache.set(assetKey, 'Image decode failed');
      this.renderCallback?.();
    };
    img.src = blobUrl;
    this.imageCache.set(assetKey, img);
  }

  ensureCameraOverlayImage(frameHandleId: string, assetUrl: string): void {
    if (this.cameraOverlayImageCache.has(frameHandleId)) return;

    const img = new Image();
    img.crossOrigin = 'anonymous';
    img.onload = () => {
      for (const key of [...this.cameraOverlayImageCache.keys()]) {
        if (key !== frameHandleId) {
          this.cameraOverlayImageCache.delete(key);
        }
      }
      this.cameraOverlayImageErrorCache.delete(frameHandleId);
      this.cameraOverlayWarpCache.clear();
      this.renderCallback?.();
    };
    img.onerror = () => {
      this.cameraOverlayImageCache.delete(frameHandleId);
      this.cameraOverlayImageErrorCache.set(frameHandleId, 'Camera overlay image decode failed');
      this.renderCallback?.();
    };
    img.src = assetUrl;
    this.cameraOverlayImageCache.set(frameHandleId, img);
  }

  /** Ensure barcode SVG path data is generated for the given barcode object. Returns the d string if ready. */
  ensureBarcodePathData(obj: ProjectObject): string | null {
    if (obj.data.type !== 'barcode') return null;
    const { barcode_type, data } = obj.data;
    const { cacheKey, request, width, height, options } = barcodeRequest({ ...obj, data: obj.data });

    const existing = this.barcodePathCache.get(cacheKey) ?? null;
    if (existing !== null && (cacheKey === request || this.barcodeRequests.get(cacheKey) === request)) return existing;
    if (this.barcodeErrorCache.has(request)) {
      // Outlines of an earlier number would be wrong now.
      this.barcodePathCache.delete(cacheKey);
      return null;
    }
    // One request at a time per barcode. A drag asks for the newest size next.
    if (this.barcodeLoading.has(cacheKey)) return existing;
    if (!(width > 0 && height > 0)) return existing;

    this.barcodeLoading.add(cacheKey);
    import('@tauri-apps/api/core')
      .then(({ invoke }) =>
        invoke<string>('generate_barcode', { barcodeType: barcode_type, data, width, height, options }),
      )
      .then((pathD) => {
        this.barcodePathCache.set(cacheKey, pathD);
        this.barcodeRequests.set(cacheKey, request);
        this.barcodeErrorCache.delete(request);
        this.barcodeLoading.delete(cacheKey);
        this.renderCallback?.();
      })
      .catch((error) => {
        const message = String(error);
        this.barcodeErrorCache.set(request, message);
        // Outlines of the earlier number would be wrong now.
        this.barcodePathCache.delete(cacheKey);
        this.barcodeLoading.delete(cacheKey);
        useNotificationStore.getState().push(i18n.t('notifications.barcode_render_failed', { detail: message }), 'error');
        this.renderCallback?.();
      });

    return existing;
  }

  private getVectorPathIdentity(commands: PathCommand[]): number {
    const existing = this.vectorPathIds.get(commands);
    if (existing !== undefined) {
      return existing;
    }
    const id = this.nextVectorPathId++;
    this.vectorPathIds.set(commands, id);
    return id;
  }

  private isHeavyVectorObject(obj: ProjectObject): boolean {
    if (obj.data.type !== 'vector_path') return false;
    return getVectorPathCommandCountForObject(obj) >= HEAVY_VECTOR_COMMAND_THRESHOLD;
  }

  // Keep the cache key stable during zoom gestures within each size tier.
  private projectedLength(obj: ProjectObject, vp: ViewportParams): number {
    const scale = pxPerMm(vp.zoom);
    return Math.max(
      Math.abs(obj.bounds.max.x - obj.bounds.min.x) * scale,
      Math.abs(obj.bounds.max.y - obj.bounds.min.y) * scale,
      1,
    );
  }

  private getProxyTierForObject(obj: ProjectObject, vp: ViewportParams): number {
    const projected = this.projectedLength(obj, vp);
    const desired = Math.max(
      VECTOR_PROXY_MIN_TIER,
      Math.min(VECTOR_PROXY_MAX_TIER, projected * 2),
    );
    if (desired <= 512) return 512;
    if (desired <= 1024) return 1024;
    return 2048;
  }

  private touchVectorProxyCache(key: string, entry: VectorProxyEntry): VectorProxyEntry {
    // Cache hits move to the most recent end without changing the pixel budget.
    const cache = this.vectorProxyCache;
    const replaced = cache.get(key);
    if (replaced) {
      cache.delete(key);
      this.vectorProxyBytes -= bitmapBytes(replaced);
    }
    this.vectorProxyBytes += bitmapBytes(entry);
    cache.set(key, entry);
    while (cache.size > VECTOR_PROXY_CACHE_LIMIT || this.vectorProxyBytes > VECTOR_PROXY_PIXEL_BYTES) {
      const oldest = cache.entries().next().value;
      if (!oldest) break;
      this.vectorProxyBytes -= bitmapBytes(oldest[1]);
      cache.delete(oldest[0]);
      oldest[1].bitmap.width = 0;
    }
    return entry;
  }

  private buildVectorProxyKey(
    obj: ProjectObject,
    color: string,
    filled: boolean,
    tier: number,
  ): string | null {
    if (obj.data.type !== 'vector_path') return null;
    const info = getVectorPathRenderInfoForObject(obj);
    if (!info) return null;
    return `${this.getVectorPathIdentity(info.commands)}:${filled ? 1 : 0}:${color}:${tier}`;
  }

  private createVectorProxyBitmap(
    obj: ProjectObject,
    color: string,
    filled: boolean,
    tier: number,
    vp: ViewportParams,
  ): VectorProxyBitmap | null {
    if (obj.data.type !== 'vector_path') return null;
    const info = getVectorPathRenderInfoForObject(obj);
    if (!info) return null;
    const bbox = info.bbox;
    const longestLocal = Math.max(bbox.width, bbox.height);
    if (longestLocal <= 0) return null;
    const subpaths = getPathSubpathRenderStates(info.commands);
    const hasClosedSubpath = subpaths.some((subpath) => subpath.closed);
    const canUseWholePathFill = !filled || !hasClosedSubpath || subpaths.every((subpath) => subpath.closed);

    const oversample = tier / this.projectedLength(obj, vp);
    const scale = tier / longestLocal;
    const width = Math.max(1, Math.round(Math.max(bbox.width, 1e-6) * scale));
    const height = Math.max(1, Math.round(Math.max(bbox.height, 1e-6) * scale));
    const cost = width * height * 4;
    if (!Number.isFinite(cost) || this.frameProxyBytes + cost > VECTOR_PROXY_PIXEL_BYTES) return null;
    const canvas = document.createElement('canvas');
    canvas.width = width;
    canvas.height = height;
    const ctx = canvas.getContext('2d');
    if (!ctx) return null;

    ctx.clearRect(0, 0, canvas.width, canvas.height);
    ctx.strokeStyle = color;
    ctx.lineWidth = 1.5 * oversample;
    if (supportsTransformedPath2DFastPath() && info.path2d && canUseWholePathFill) {
      const mapped = new Path2D();
      mapped.addPath(
        info.path2d,
        new DOMMatrix([
          scale,
          0,
          0,
          scale,
          -bbox.minX * scale,
          -bbox.minY * scale,
        ]),
      );
      if (filled && hasClosedSubpath) {
        ctx.fillStyle = color;
        ctx.fill(mapped, 'evenodd');
      }
      ctx.stroke(mapped);
      return canvas;
    }

    const mapLocal = (x: number, y: number) => ({
      x: (x - bbox.minX) * scale,
      y: (y - bbox.minY) * scale,
    });

    const drawCommands = (commands: PathCommand[], forceClose: boolean): void => {
      for (const cmd of commands) {
        switch (cmd.type) {
          case 'M': {
            const pt = mapLocal(cmd.x, cmd.y);
            ctx.moveTo(pt.x, pt.y);
            break;
          }
          case 'L': {
            const pt = mapLocal(cmd.x, cmd.y);
            ctx.lineTo(pt.x, pt.y);
            break;
          }
          case 'Q': {
            const cp = mapLocal(cmd.x1!, cmd.y1!);
            const pt = mapLocal(cmd.x, cmd.y);
            ctx.quadraticCurveTo(cp.x, cp.y, pt.x, pt.y);
            break;
          }
          case 'C': {
            const cp1 = mapLocal(cmd.x1!, cmd.y1!);
            const cp2 = mapLocal(cmd.x2!, cmd.y2!);
            const pt = mapLocal(cmd.x, cmd.y);
            ctx.bezierCurveTo(cp1.x, cp1.y, cp2.x, cp2.y, pt.x, pt.y);
            break;
          }
          case 'Z':
            ctx.closePath();
            break;
        }
      }

      if (forceClose && commands[commands.length - 1]?.type !== 'Z') {
        ctx.closePath();
      }
    };

    if (filled && hasClosedSubpath) {
      ctx.beginPath();
      for (const subpath of subpaths) {
        if (subpath.closed) {
          drawCommands(subpath.commands, true);
        }
      }
      ctx.fillStyle = color;
      ctx.fill('evenodd');
    }

    ctx.beginPath();
    for (const subpath of subpaths) {
      drawCommands(subpath.commands, subpath.closed);
    }
    ctx.stroke();
    return canvas;
  }

  private getOrCreateVectorProxy(
    obj: ProjectObject,
    color: string,
    filled: boolean,
    vp: ViewportParams,
  ): VectorProxyEntry | null {
    const tier = this.getProxyTierForObject(obj, vp);
    const key = this.buildVectorProxyKey(obj, color, filled, tier);
    if (!key) return null;

    const cached = this.vectorProxyCache.get(key);
    if (cached && this.frameProxies.has(key)) return cached;
    // Keep the working set stable even when more than a cacheful is visible.
    // Draw overflow directly instead of rebuilding every bitmap on every pan.
    if (this.frameProxies.size >= VECTOR_PROXY_CACHE_LIMIT) return null;
    let entry = cached;
    if (!entry) {
      const bitmap = this.createVectorProxyBitmap(obj, color, filled, tier, vp);
      if (!bitmap) return null;
      entry = { bitmap, tier };
    }
    const bytes = bitmapBytes(entry);
    if (this.frameProxyBytes + bytes > VECTOR_PROXY_PIXEL_BYTES) return null;
    this.frameProxies.add(key);
    this.frameProxyBytes += bytes;
    return this.touchVectorProxyCache(key, entry);
  }

  private drawVectorProxy(
    ctx: CanvasRenderingContext2D,
    obj: ProjectObject,
    color: string,
    vp: ViewportParams,
    filled: boolean,
  ): boolean {
    const proxy = this.getOrCreateVectorProxy(obj, color, filled, vp);
    if (!proxy) return false;

    const topLeft = worldToScreen(obj.bounds.min, vp);
    const scale = pxPerMm(vp.zoom);
    const w = Math.abs(obj.bounds.max.x - obj.bounds.min.x) * scale;
    const h = Math.abs(obj.bounds.max.y - obj.bounds.min.y) * scale;
    if (w <= 0 || h <= 0) return false;

    ctx.save();
    applyTransform(ctx, obj.transform, vp, obj.bounds);
    ctx.drawImage(proxy.bitmap, topLeft.x, topLeft.y, w, h);
    ctx.restore();
    return true;
  }

  private shouldUseVectorProxy(obj: ProjectObject, _interactionState?: CanvasInteractionState): boolean {
    // Heavy imported SVG paths are expensive even while the scene is idle.
    // Keep the proxy always-on so redraws do not fall back to replaying
    // thousands of path commands on every base-scene paint.
    return this.isHeavyVectorObject(obj);
  }

  private isObjectCulled(obj: ProjectObject, vp: ViewportParams): boolean {
    const bounds = getCachedTransformedBoundsWorld(obj);
    const corners = [
      worldToScreen(bounds.min, vp),
      worldToScreen({ x: bounds.max.x, y: bounds.min.y }, vp),
      worldToScreen(bounds.max, vp),
      worldToScreen({ x: bounds.min.x, y: bounds.max.y }, vp),
    ];
    let minX = Infinity;
    let minY = Infinity;
    let maxX = -Infinity;
    let maxY = -Infinity;
    for (const corner of corners) {
      minX = Math.min(minX, corner.x);
      minY = Math.min(minY, corner.y);
      maxX = Math.max(maxX, corner.x);
      maxY = Math.max(maxY, corner.y);
    }

    return (
      maxX < -VIEWPORT_CULL_MARGIN_PX ||
      maxY < -VIEWPORT_CULL_MARGIN_PX ||
      minX > vp.canvasWidth + VIEWPORT_CULL_MARGIN_PX ||
      minY > vp.canvasHeight + VIEWPORT_CULL_MARGIN_PX
    );
  }

  private resolveRenderableDataRef(
    obj: ProjectObject,
    allObjects: ProjectObject[],
  ): ProjectObject['data'] {
    return this.resolveConcreteObject(obj, allObjects)?.data ?? obj.data;
  }

  private resolveConcreteObject(
    obj: ProjectObject,
    allObjects: ProjectObject[],
  ): ProjectObject | null {
    if (obj.data.type !== 'virtual_clone') {
      return obj;
    }
    let sourceId = obj.data.source_id;
    let sourceObj = allObjects.find((candidate) => candidate.id === sourceId);
    let depth = 0;
    while (sourceObj && sourceObj.data.type === 'virtual_clone' && depth <= 10) {
      sourceId = sourceObj.data.source_id;
      sourceObj = allObjects.find((candidate) => candidate.id === sourceId);
      depth++;
    }
    if (!sourceObj || sourceObj.data.type === 'virtual_clone') {
      return null;
    }
    return {
      ...sourceObj,
      id: obj.id,
      bounds: obj.bounds,
      transform: obj.transform,
      layer_id: obj.layer_id,
    };
  }

  private drawLayerCompoundFill(
    ctx: CanvasRenderingContext2D,
    layer: Layer,
    layerObjects: ProjectObject[],
    allObjects: ProjectObject[],
    vp: ViewportParams,
    fillOpacity: number,
    toolOverlay: ToolOverlay,
  ): Set<string> {
    // The active node path is in-flight geometry rather than project geometry.
    // Keep the layer on its existing per-object rendering during that edit so
    // the compound pass never flashes stale contours under the live path.
    if (
      layerObjects.length < 2
      || (toolOverlay.type === 'node-edit'
        && layerObjects.some((object) => object.id === toolOverlay.objectId))
    ) {
      return new Set();
    }

    const compoundObjectIds = new Set<string>();
    ctx.save();
    if (layer.enabled === false) ctx.globalAlpha *= 0.3;
    ctx.globalAlpha *= fillOpacity;
    if (layer.is_tool_layer === true) ctx.globalAlpha *= 0.6;
    ctx.fillStyle = layer.color_tag;
    ctx.beginPath();

    for (const object of layerObjects) {
      const resolved = this.resolveConcreteObject(object, allObjects);
      if (!resolved || this.isObjectCulled(resolved, vp)) continue;
      if (appendObjectScreenFillPath(ctx, resolved, vp)) {
        compoundObjectIds.add(object.id);
      }
    }

    if (compoundObjectIds.size >= 2) {
      ctx.fill('evenodd');
    } else {
      compoundObjectIds.clear();
    }
    ctx.restore();
    return compoundObjectIds;
  }

  private buildRasterMaskRenderContext(
    obj: ProjectObject,
    allObjects: ProjectObject[],
    vp: ViewportParams,
    maskVisibility = 0,
  ): RasterMaskRenderContext | null {
    if (obj.data.type !== 'raster_image') return null;
    const masks = obj.data.masks ?? [];
    if (masks.length === 0) return null;

    const context: RasterMaskRenderContext = { inside: [], outside: [], visibility: maskVisibility / 100 };
    for (const mask of masks) {
      const maskObj = allObjects.find((candidate) => candidate.id === mask.object_id);
      if (!maskObj) continue;
      const resolvedMask = this.resolveConcreteObject(maskObj, allObjects);
      if (!resolvedMask) continue;
      const path = buildObjectScreenMaskPath(resolvedMask, vp);
      if (!path) continue;
      if (mask.polarity === 'keep_outside') {
        context.outside.push(path);
      } else {
        context.inside.push(path);
      }
    }

    return context.inside.length > 0 || context.outside.length > 0 ? context : null;
  }

  private drawObjectWithRasterMasks(
    ctx: CanvasRenderingContext2D,
    obj: ProjectObject,
    layer: Layer,
    vp: ViewportParams,
    allObjects: ProjectObject[],
    theme: CanvasTheme,
    filled: boolean | undefined,
    isToolLayer: boolean,
    useLayerAppearance: boolean,
    maskVisibility?: number,
  ): void {
    if (obj.data.type === 'raster_image') {
      if (isToolLayer) {
        ctx.save();
        ctx.globalAlpha = 0.6;
        ctx.setLineDash([8, 4]);
      }
      drawRasterImage(
        ctx,
        obj,
        layer.color_tag,
        vp,
        this.imageCache,
        this.imageErrorCache,
        this.buildRasterMaskRenderContext(obj, allObjects, vp, maskVisibility),
        imageRasterSettings(layer),
      );
      if (isToolLayer) {
        ctx.restore();
      }
      return;
    }

    drawObject(
      ctx,
      obj,
      layer,
      vp,
      this.imageCache,
      theme,
      filled,
      isToolLayer,
      this.barcodePathCache,
      this.imageErrorCache,
      useLayerAppearance,
    );
  }

  private getObjectScreenRect(obj: ProjectObject, vp: ViewportParams): ScreenRect {
    const bounds = getCachedTransformedBoundsWorld(obj);
    const min = worldToScreen(bounds.min, vp);
    const max = worldToScreen(bounds.max, vp);
    return {
      minX: Math.min(min.x, max.x) - BASE_DIRTY_RECT_PADDING_PX,
      minY: Math.min(min.y, max.y) - BASE_DIRTY_RECT_PADDING_PX,
      maxX: Math.max(min.x, max.x) + BASE_DIRTY_RECT_PADDING_PX,
      maxY: Math.max(min.y, max.y) + BASE_DIRTY_RECT_PADDING_PX,
    };
  }

  private clampScreenRect(rect: ScreenRect, vp: ViewportParams): ScreenRect | null {
    const clamped: ScreenRect = {
      minX: Math.max(0, Math.floor(rect.minX)),
      minY: Math.max(0, Math.floor(rect.minY)),
      maxX: Math.min(vp.canvasWidth, Math.ceil(rect.maxX)),
      maxY: Math.min(vp.canvasHeight, Math.ceil(rect.maxY)),
    };
    if (clamped.maxX <= clamped.minX || clamped.maxY <= clamped.minY) {
      return null;
    }
    return clamped;
  }

  private rectEquals(a: ScreenRect, b: ScreenRect): boolean {
    return (
      a.minX === b.minX &&
      a.minY === b.minY &&
      a.maxX === b.maxX &&
      a.maxY === b.maxY
    );
  }

  private unionRects(a: ScreenRect | null, b: ScreenRect): ScreenRect {
    if (!a) return { ...b };
    return {
      minX: Math.min(a.minX, b.minX),
      minY: Math.min(a.minY, b.minY),
      maxX: Math.max(a.maxX, b.maxX),
      maxY: Math.max(a.maxY, b.maxY),
    };
  }

  private shouldForceFullBaseRedraw(): boolean {
    return (
      (
        globalThis as typeof globalThis & {
          __BB_FORCE_FULL_BASE_REDRAW?: boolean;
        }
      ).__BB_FORCE_FULL_BASE_REDRAW === true
    );
  }

  private getBaseSceneSignature(params: RenderParams, previewedLayerIds: Set<string>): string | null {
    if (params.toolOverlay.type === 'node-edit') {
      return null;
    }
    const previewRevision = params.previewData
      ? `${params.previewData.plan_id}:${params.previewData.revision_hash}`
      : 'none';
    const cameraOverlaySignature = params.cameraOverlay
      ? [
          params.cameraOverlay.frameHandleId,
          params.cameraOverlay.widthPx,
          params.cameraOverlay.heightPx,
          params.cameraOverlay.imageWarp?.homography.join(',') ?? '',
          params.cameraOverlay.imageWarp?.radial_coefficient ?? '',
          JSON.stringify(params.cameraOverlay.imageWarp?.pinhole_lens ?? null),
          JSON.stringify(params.cameraOverlay.imageWarp?.fisheye_lens ?? null),
          params.cameraOverlay.opacity,
          params.cameraOverlay.tone?.exposure ?? 0,
          params.cameraOverlay.tone?.shadows ?? 0,
          params.cameraOverlay.transform.scale,
          params.cameraOverlay.transform.rotation_deg,
          params.cameraOverlay.transform.translation_x,
          params.cameraOverlay.transform.translation_y,
        ].join(':')
      : 'none';
    const measuredArea = params.cameraMeasuredArea;
    const measuredAreaSignature = measuredArea
      ? [...measuredArea.areaMm, ...(measuredArea.centeredBedMm ?? [])].join(',')
      : 'none';
    const layerSignature = params.layers
      .map((layer) => {
        const settings = imageRasterSettings(layer);
        return [
          layer.id,
          layer.enabled !== false ? 1 : 0,
          layer.visible !== false ? 1 : 0,
          layer.color_tag ?? '',
          layer.is_tool_layer === true ? 1 : 0,
          layer.fill_opacity ?? 1,
          layer.entries.map((entry) => entry.operation).join(','),
          settings?.invert ? 1 : 0,
          settings?.pass_through ? 1 : 0,
          settings?.mode === 'depth_map' ? 1 : 0,
        ].join(':');
      })
      .join('|');
    const isolationObject = params.selectionIsolationObjectId
      ? params.objects.find((object) => object.id === params.selectionIsolationObjectId)
      : null;
    const isolationBounds = isolationObject
      ? getCachedTransformedBoundsWorld(isolationObject)
      : null;
    const isolationSignature = isolationObject && isolationBounds
      ? [
          isolationObject.id,
          isolationBounds.min.x,
          isolationBounds.min.y,
          isolationBounds.max.x,
          isolationBounds.max.y,
        ].join(':')
      : 'none';
    return [
      params.workspace.bed_width_mm,
      params.workspace.bed_height_mm,
      params.workspace.origin,
      params.vp.offset.x,
      params.vp.offset.y,
      params.vp.zoom,
      params.vp.canvasWidth,
      params.vp.canvasHeight,
      params.gridVisible ? 1 : 0,
      params.showOrigin !== false ? 1 : 0,
      params.centeredCoordinates === true ? 1 : 0,
      cylinderBandSignature(params.cylinderBand),
      params.gridSpacingMm,
      // The theme id fixes every theme colour, the marker colours included.
      params.theme?.id ?? DARK_THEME.id,
      params.antialiasing !== false ? 1 : 0,
      params.filledRendering === true ? 1 : 0,
      params.maskVisibility ?? 0,
      params.useLayerAppearance === true ? 1 : 0,
      params.displayUnit ?? 'mm',
      params.showPreview ? 1 : 0,
      previewRevision,
      cameraOverlaySignature,
      measuredAreaSignature,
      [...previewedLayerIds].sort().join(','),
      params.skipObjectId ?? '',
      params.flashedLayerId ?? '',
      params.toolOverlay.type === 'mesh-deform' ? 'mesh-deform' : '',
      params.showLastPosition ? 1 : 0,
      params.laserPosition?.x ?? '',
      params.laserPosition?.y ?? '',
      params.showLastPosition ? params.laserMarkerTone ?? 'neutral' : '',
      params.interactionState?.active ? 1 : 0,
      params.interactionState?.kind ?? 'none',
      isolationSignature,
      layerSignature,
    ].join('~');
  }

  private buildBaseObjectSnapshots(
    visibleObjects: ProjectObject[],
    allObjects: ProjectObject[],
    vp: ViewportParams,
  ): Map<string, BaseSceneObjectSnapshot> {
    const snapshots = new Map<string, BaseSceneObjectSnapshot>();
    for (const obj of visibleObjects) {
      snapshots.set(obj.id, {
        rect: this.getObjectScreenRect(obj, vp),
        dataRef: this.resolveRenderableDataRef(obj, allObjects),
        layerId: obj.layer_id,
        zIndex: obj.z_index,
      });
    }
    return snapshots;
  }

  private computeDirtyBaseRect(
    current: Map<string, BaseSceneObjectSnapshot>,
    previous: Map<string, BaseSceneObjectSnapshot>,
    vp: ViewportParams,
  ): ScreenRect | null {
    let dirty: ScreenRect | null = null;

    for (const [id, snapshot] of current) {
      const prev = previous.get(id);
      if (!prev) {
        dirty = this.unionRects(dirty, snapshot.rect);
        continue;
      }
      if (
        !this.rectEquals(snapshot.rect, prev.rect) ||
        snapshot.dataRef !== prev.dataRef ||
        snapshot.layerId !== prev.layerId ||
        snapshot.zIndex !== prev.zIndex
      ) {
        dirty = this.unionRects(dirty, snapshot.rect);
        dirty = this.unionRects(dirty, prev.rect);
      }
    }

    for (const [id, snapshot] of previous) {
      if (!current.has(id)) {
        dirty = this.unionRects(dirty, snapshot.rect);
      }
    }

    return dirty ? this.clampScreenRect(dirty, vp) : null;
  }

  // The preview deliberately retains the previous picture during decoding.
  // Only a completed draw can identify the pixels in an exported screenshot.
  paintedCameraFrameId: string | null = null;

  private drawCameraOverlay(
    ctx: CanvasRenderingContext2D,
    requested: CameraOverlayRenderParams | null | undefined,
    vp: ViewportParams,
  ): void {
    this.paintedCameraFrameId = null;
    if (!requested) this.lastCameraOverlay = null;
    if (!requested || requested.opacity <= 0) {
      return;
    }
    if (this.cameraOverlayImageErrorCache.has(requested.frameHandleId)) {
      return;
    }

    const loaded = this.cameraOverlayImageCache.get(requested.frameHandleId);
    if (loaded?.complete && loaded.naturalWidth > 0) {
      this.lastCameraOverlay = { image: loaded, overlay: requested };
    }
    // A new picture takes a moment to load. Keep the previous one, placed
    // where it was, so the canvas does not blink.
    if (!this.lastCameraOverlay) return;
    const { image } = this.lastCameraOverlay;
    const overlay = { ...this.lastCameraOverlay.overlay, opacity: requested.opacity, tone: requested.tone };

    const corrected = overlay.imageWarp
      ? this.correctedCameraOverlayImage(image, overlay)
      : image;
    if (!corrected) return;
    const drawable = this.tonedCameraOverlayImage(corrected, overlay);

    const transform = cameraOverlayCanvasTransform(overlay.transform, vp);
    ctx.save();
    ctx.globalAlpha *= Math.max(0, Math.min(1, overlay.opacity));
    ctx.translate(transform.translateX, transform.translateY);
    ctx.rotate(transform.rotationRad);
    ctx.scale(transform.scale, transform.scale);
    ctx.drawImage(drawable, 0, 0, overlay.widthPx, overlay.heightPx);
    this.paintedCameraFrameId = overlay.frameHandleId;
    ctx.restore();
  }

  private drawCameraMeasuredArea(
    ctx: CanvasRenderingContext2D,
    measured: RenderParams['cameraMeasuredArea'],
    workspace: Workspace,
    vp: ViewportParams,
  ): void {
    if (!measured) return;
    const [x, y, width, height] = measured.areaMm;
    if (![x, y, width, height].every(Number.isFinite) || width <= 0 || height <= 0) return;
    // The same centring the camera picture gets, so the outline sits on it.
    const offset = cameraBedOffset(measured.centeredBedMm, workspace);
    const a = worldToScreen({ x: x + offset.x, y: y + offset.y }, vp);
    const b = worldToScreen({ x: x + offset.x + width, y: y + offset.y + height }, vp);
    ctx.save();
    ctx.strokeStyle = CAMERA_MEASURED_AREA_STROKE;
    ctx.lineWidth = 1.5;
    ctx.setLineDash([8, 5]);
    ctx.strokeRect(Math.min(a.x, b.x), Math.min(a.y, b.y), Math.abs(b.x - a.x), Math.abs(b.y - a.y));
    ctx.setLineDash([]);
    ctx.restore();
  }

  /** The picture with Exposure and Shadows applied, kept until either changes. */
  private tonedCameraOverlayImage(
    source: HTMLImageElement | HTMLCanvasElement,
    overlay: CameraOverlayRenderParams,
  ): HTMLImageElement | HTMLCanvasElement {
    const tone = overlay.tone;
    if (!tone || isNeutralCameraTone(tone)) {
      this.cameraOverlayToneCache = null;
      return source;
    }
    const cached = this.cameraOverlayToneCache;
    if (cached && cached.source === source && cached.exposure === tone.exposure && cached.shadows === tone.shadows) {
      return cached.canvas ?? source;
    }
    const width = source instanceof HTMLImageElement ? source.naturalWidth : source.width;
    const height = source instanceof HTMLImageElement ? source.naturalHeight : source.height;
    const canvas = document.createElement('canvas');
    canvas.width = width;
    canvas.height = height;
    const context = canvas.getContext('2d', { willReadFrequently: true });
    let toned = false;
    if (context && width > 0 && height > 0) {
      context.drawImage(source, 0, 0, width, height);
      toned = applyCameraTone(context, width, height, tone);
    }
    this.cameraOverlayToneCache = { source, exposure: tone.exposure, shadows: tone.shadows, canvas: toned ? canvas : null };
    return toned ? canvas : source;
  }

  private correctedCameraOverlayImage(
    image: HTMLImageElement,
    overlay: CameraOverlayRenderParams,
  ): HTMLCanvasElement | null {
    const warp = overlay.imageWarp;
    if (!warp) return null;
    const cacheKey = [
      overlay.frameHandleId,
      overlay.sourceWidthPx,
      overlay.sourceHeightPx,
      warp.output_width_px,
      warp.output_height_px,
      warp.radial_coefficient,
      JSON.stringify(warp.pinhole_lens ?? null),
      JSON.stringify(warp.fisheye_lens ?? null),
      ...warp.homography,
    ].join(':');
    const cached = this.cameraOverlayWarpCache.get(cacheKey);
    if (cached) return cached;

    const canvas = document.createElement('canvas');
    canvas.width = warp.output_width_px;
    canvas.height = warp.output_height_px;
    const context = canvas.getContext('2d');
    if (!context) return null;

    drawCorrectedCameraImage(context, image, overlay.sourceWidthPx, overlay.sourceHeightPx, warp);

    this.cameraOverlayWarpCache.clear();
    this.cameraOverlayWarpCache.set(cacheKey, canvas);
    return canvas;
  }

  private drawCameraOverlayAdjustHandles(
    ctx: CanvasRenderingContext2D,
    widthPx: number,
    heightPx: number,
    transform: CameraOverlayRenderParams['transform'],
    vp: ViewportParams,
  ): void {
    const handles = cameraOverlayScreenHandleGeometry(widthPx, heightPx, transform, vp);
    const half = CAMERA_OVERLAY_HANDLE_SIZE_PX / 2;
    ctx.save();
    ctx.strokeStyle = '#38bdf8';
    ctx.fillStyle = '#0f172a';
    ctx.lineWidth = 1.5;
    ctx.setLineDash([5, 3]);
    ctx.beginPath();
    handles.corners.forEach((handle, index) => {
      if (index === 0) ctx.moveTo(handle.screen.x, handle.screen.y);
      else ctx.lineTo(handle.screen.x, handle.screen.y);
    });
    ctx.closePath();
    ctx.stroke();
    ctx.setLineDash([]);
    for (const handle of handles.corners) {
      ctx.fillRect(
        handle.screen.x - half,
        handle.screen.y - half,
        CAMERA_OVERLAY_HANDLE_SIZE_PX,
        CAMERA_OVERLAY_HANDLE_SIZE_PX,
      );
      ctx.strokeRect(
        handle.screen.x - half,
        handle.screen.y - half,
        CAMERA_OVERLAY_HANDLE_SIZE_PX,
        CAMERA_OVERLAY_HANDLE_SIZE_PX,
      );
    }
    ctx.beginPath();
    ctx.moveTo(
      (handles.corners[0].screen.x + handles.corners[1].screen.x) / 2,
      (handles.corners[0].screen.y + handles.corners[1].screen.y) / 2,
    );
    ctx.lineTo(handles.rotation.x, handles.rotation.y);
    ctx.stroke();
    ctx.beginPath();
    ctx.arc(handles.rotation.x, handles.rotation.y, half, 0, Math.PI * 2);
    ctx.fill();
    ctx.stroke();
    ctx.restore();
  }

  private drawMeasureInspection(
    ctx: CanvasRenderingContext2D,
    overlay: Extract<ToolOverlay, { type: 'measure-inspection' }>,
    params: RenderParams,
    displayUnit: 'mm' | 'inches',
    theme: CanvasTheme,
  ): void {
    const { objects, layers, vp } = params;
    const drawHighlightedObject = (objectId: string, color: string, alpha: number) => {
      const object = objects.find((candidate) => candidate.id === objectId);
      if (object) {
        const sourceLayer = layers.find((layer) => layer.id === object.layer_id);
        const highlightLayer: Layer = sourceLayer
          ? { ...sourceLayer, color_tag: color, is_tool_layer: false }
          : {
              id: 'measure-highlight',
              name: 'Measure Highlight',
              entries: [],
              enabled: true,
              order_index: 0,
              color_tag: color,
              visible: true,
              is_tool_layer: false,
            };
        ctx.save();
        ctx.globalAlpha = alpha;
        drawObject(
          ctx,
          object,
          highlightLayer,
          vp,
          this.imageCache,
          theme,
          false,
          false,
          this.barcodePathCache,
          this.imageErrorCache,
        );
        ctx.restore();
      }
    };

    if (overlay.pending?.kind === 'gap') {
      drawHighlightedObject(overlay.pending.objectId, '#ffd43b', 0.95);
    }
    if (overlay.hoverObjectId) {
      drawHighlightedObject(overlay.hoverObjectId, MEASURE_OBJECT_STROKE, 0.95);
    }

    if (overlay.hoverSegment) {
      const start = worldToScreen(overlay.hoverSegment.start, vp);
      const end = worldToScreen(overlay.hoverSegment.end, vp);
      ctx.save();
      ctx.strokeStyle = MEASURE_SEGMENT_STROKE;
      ctx.fillStyle = MEASURE_SEGMENT_STROKE;
      ctx.lineWidth = 2.25;
      ctx.beginPath();
      ctx.moveTo(start.x, start.y);
      ctx.lineTo(end.x, end.y);
      ctx.stroke();
      for (const point of [start, end]) {
        ctx.beginPath();
        ctx.arc(point.x, point.y, 3, 0, Math.PI * 2);
        ctx.fill();
      }
      ctx.restore();
    }

    if (overlay.pending?.kind === 'angle') {
      this.drawMeasurementSegment(ctx, overlay.pending.segment, vp, '#ffd43b', 3);
    }

    if (overlay.pending?.kind === 'linear' && !overlay.draft) {
      const point = worldToScreen(overlay.pending.start, vp);
      ctx.save();
      ctx.fillStyle = '#ffd43b';
      ctx.strokeStyle = 'rgba(12, 15, 19, 0.9)';
      ctx.lineWidth = 1.5;
      ctx.beginPath();
      ctx.arc(point.x, point.y, 4, 0, Math.PI * 2);
      ctx.fill();
      ctx.stroke();
      ctx.restore();
    }

    if (overlay.draft) {
      drawMeasureLine(
        ctx,
        worldToScreen(overlay.draft.start, vp),
        worldToScreen(overlay.draft.end, vp),
        overlay.draft.lengthMm,
        overlay.draft.angleDeg,
        displayUnit,
      );
    }

    if (overlay.result) {
      this.drawMeasurementResult(ctx, overlay.result, vp, displayUnit);
    }
  }

  private drawMeasurementSegment(
    ctx: CanvasRenderingContext2D,
    segment: MeasurementSegmentMetrics,
    vp: ViewportParams,
    color: string,
    lineWidth = 2,
  ): void {
    const start = worldToScreen(segment.start, vp);
    const end = worldToScreen(segment.end, vp);
    ctx.save();
    ctx.strokeStyle = color;
    ctx.fillStyle = color;
    ctx.lineWidth = lineWidth;
    ctx.beginPath();
    ctx.moveTo(start.x, start.y);
    ctx.lineTo(end.x, end.y);
    ctx.stroke();
    for (const point of [start, end]) {
      ctx.beginPath();
      ctx.arc(point.x, point.y, 3, 0, Math.PI * 2);
      ctx.fill();
    }
    ctx.restore();
  }

  private drawMeasurementLabel(
    ctx: CanvasRenderingContext2D,
    screenPoint: Point2D,
    label: string,
  ): void {
    ctx.save();
    ctx.font = '600 11px system-ui, sans-serif';
    ctx.textAlign = 'center';
    ctx.textBaseline = 'middle';
    const width = ctx.measureText(label).width + 12;
    const height = 22;
    ctx.fillStyle = 'rgba(12, 15, 19, 0.92)';
    ctx.strokeStyle = '#ffd43b';
    ctx.lineWidth = 1;
    ctx.fillRect(screenPoint.x - width / 2, screenPoint.y - height / 2, width, height);
    ctx.strokeRect(screenPoint.x - width / 2, screenPoint.y - height / 2, width, height);
    ctx.fillStyle = '#ffd43b';
    ctx.fillText(label, screenPoint.x, screenPoint.y + 0.5);
    ctx.restore();
  }

  private drawMeasurementResult(
    ctx: CanvasRenderingContext2D,
    result: MeasurementResult,
    vp: ViewportParams,
    displayUnit: 'mm' | 'inches',
  ): void {
    const formatLength = (valueMm: number) => {
      if (displayUnit === 'inches') return `${(valueMm / 25.4).toFixed(3)} in`;
      return `${valueMm.toFixed(2)} mm`;
    };

    if (result.kind === 'linear' || result.kind === 'gap') {
      drawMeasureLine(
        ctx,
        worldToScreen(result.start, vp),
        worldToScreen(result.end, vp),
        result.lengthMm,
        result.angleDeg,
        displayUnit,
      );
      return;
    }

    if (result.kind === 'angle') {
      this.drawMeasurementSegment(ctx, result.first, vp, '#ffd43b', 2.5);
      this.drawMeasurementSegment(ctx, result.second, vp, '#ffd43b', 2.5);
      this.drawMeasurementLabel(
        ctx,
        worldToScreen(result.labelPoint, vp),
        `${result.angleDeg.toFixed(1)}°`,
      );
      return;
    }

    const center = worldToScreen(result.center, vp);
    const edge = worldToScreen(result.edgePoint, vp);
    ctx.save();
    ctx.strokeStyle = '#ffd43b';
    ctx.lineWidth = 1.5;
    ctx.setLineDash([6, 3]);
    ctx.beginPath();
    ctx.moveTo(center.x, center.y);
    ctx.lineTo(edge.x, edge.y);
    ctx.stroke();
    ctx.setLineDash([]);
    for (const point of [center, edge]) {
      ctx.beginPath();
      ctx.arc(point.x, point.y, 3, 0, Math.PI * 2);
      ctx.fillStyle = '#ffd43b';
      ctx.fill();
    }
    ctx.restore();
    const label = result.circular
      ? `R ${formatLength(result.radiusXmm)}  Ø ${formatLength(result.diameterXmm)}`
      : `Rx ${formatLength(result.radiusXmm)}  Ry ${formatLength(result.radiusYmm)}`;
    this.drawMeasurementLabel(ctx, { x: (center.x + edge.x) / 2, y: (center.y + edge.y) / 2 - 12 }, label);
  }

  private drawBaseSceneContents(
    params: RenderParams,
    visibleObjects: ProjectObject[],
    theme: CanvasTheme,
    displayUnit: 'mm' | 'inches',
    dirtyRect?: ScreenRect | null,
  ): void {
    const { ctx } = this;
    const {
      workspace,
      objects,
      layers,
      vp,
      gridVisible,
      gridSpacingMm,
      toolOverlay,
      previewData,
      showPreview,
    } = params;

    ctx.fillStyle = theme.canvasBg;
    ctx.fillRect(0, 0, vp.canvasWidth, vp.canvasHeight);

    let skipBedShadow = false;
    if (dirtyRect) {
      const topLeft = worldToScreen({ x: 0, y: 0 }, vp);
      const bedW = workspace.bed_width_mm * pxPerMm(vp.zoom);
      const bedH = workspace.bed_height_mm * pxPerMm(vp.zoom);
      skipBedShadow =
        dirtyRect.minX >= topLeft.x &&
        dirtyRect.minY >= topLeft.y &&
        dirtyRect.maxX <= topLeft.x + bedW &&
        dirtyRect.maxY <= topLeft.y + bedH;
    }
    drawBed(ctx, workspace, vp, theme, skipBedShadow ? { skipShadow: true } : undefined);
    if (gridVisible) {
      drawGrid(ctx, workspace, vp, gridSpacingMm, theme, displayUnit, params.centeredCoordinates === true);
    }
    drawCylinderBand(ctx, params.cylinderBand, workspace, vp, theme);
    this.drawCameraOverlay(ctx, params.cameraOverlay, vp);
    this.drawCameraMeasuredArea(ctx, params.cameraMeasuredArea, workspace, vp);
    if (params.showOrigin !== false) drawOrigin(ctx, workspace, vp, theme);

    const layerMap = new Map(layers.map((l) => [l.id, l]));
    const objectsByLayer = new Map<string, ProjectObject[]>();
    for (const object of visibleObjects) {
      const layerObjects = objectsByLayer.get(object.layer_id);
      if (layerObjects) layerObjects.push(object);
      else objectsByLayer.set(object.layer_id, [object]);
    }
    const compoundFillIdsByLayer = new Map<string, Set<string>>();

    for (const obj of visibleObjects) {
      const layer = layerMap.get(obj.layer_id);
      if (!layer) continue;
      const isToolLayer = layer.is_tool_layer === true;
      const layerDisabled = layer.enabled === false;
      const filled = params.useLayerAppearance
        ? layerUsesFilledAppearance(layer)
        : params.filledRendering === true;
      const fillOpacity = params.useLayerAppearance && filled ? layerFillOpacity(layer) : 1;
      let compoundFillIds = compoundFillIdsByLayer.get(layer.id);
      if (!compoundFillIds) {
        compoundFillIds = filled
          ? this.drawLayerCompoundFill(
              ctx,
              layer,
              objectsByLayer.get(layer.id) ?? [],
              objects,
              vp,
              fillOpacity,
              toolOverlay,
            )
          : new Set();
        compoundFillIdsByLayer.set(layer.id, compoundFillIds);
      }
      const objectFilled = filled && !compoundFillIds.has(obj.id);

      if (obj.data.type === 'virtual_clone') {
        const cloneData = obj.data;
        let sourceObj = objects.find((o) => o.id === cloneData.source_id);
        let depth = 0;
        while (sourceObj && sourceObj.data.type === 'virtual_clone' && depth <= 10) {
          const sourceCloneData = sourceObj.data;
          sourceObj = objects.find((o) => o.id === sourceCloneData.source_id);
          depth++;
        }
        if (sourceObj && sourceObj.data.type !== 'virtual_clone') {
          const resolved = {
            ...sourceObj,
            id: obj.id,
            bounds: obj.bounds,
            transform: obj.transform,
            layer_id: obj.layer_id,
          };
          if (this.isObjectCulled(resolved, vp)) {
            continue;
          }
          this.ensureBarcodePathData(resolved);
          ctx.save();
          if (layerDisabled) ctx.globalAlpha *= 0.3;
          ctx.globalAlpha *= fillOpacity;
          ctx.globalAlpha *= 0.6;
          ctx.setLineDash([4, 4]);
          const usedProxy =
            resolved.data.type === 'vector_path' &&
            this.shouldUseVectorProxy(resolved, params.interactionState) &&
            this.drawVectorProxy(ctx, resolved, layer.color_tag, vp, objectFilled);
          if (!usedProxy) {
            this.drawObjectWithRasterMasks(
              ctx,
              resolved,
              layer,
              vp,
              objects,
              theme,
              objectFilled,
              isToolLayer,
              params.useLayerAppearance === true,
              params.maskVisibility,
            );
          }
          ctx.restore();
        }
        continue;
      }

      if (obj.data.type === 'barcode') {
        this.ensureBarcodePathData(obj);
      }

      if (
        toolOverlay.type === 'node-edit' &&
        toolOverlay.objectId === obj.id
      ) {
        const needsLayerContext = isToolLayer || layerDisabled || fillOpacity < 1;
        if (needsLayerContext) {
          ctx.save();
          if (layerDisabled) ctx.globalAlpha *= 0.3;
          ctx.globalAlpha *= fillOpacity;
          if (isToolLayer) {
            ctx.globalAlpha *= 0.6;
            ctx.setLineDash([8, 4]);
          }
        }
        drawEditableVectorPath(
          ctx,
          toolOverlay.paths,
          layer.color_tag,
          vp,
          toolOverlay.nodeToWorld,
          objectFilled,
        );
        if (needsLayerContext) {
          ctx.restore();
        }
      } else {
        if (this.isObjectCulled(obj, vp)) {
          continue;
        }
        const needsLayerContext = layerDisabled || fillOpacity < 1;
        if (needsLayerContext) {
          ctx.save();
          if (layerDisabled) ctx.globalAlpha *= 0.3;
          ctx.globalAlpha *= fillOpacity;
        }
        const usedProxy =
          obj.data.type === 'vector_path' &&
          this.shouldUseVectorProxy(obj, params.interactionState) &&
          this.drawVectorProxy(ctx, obj, layer.color_tag, vp, objectFilled);
        if (!usedProxy) {
          this.drawObjectWithRasterMasks(
            ctx,
            obj,
            layer,
            vp,
            objects,
            theme,
            objectFilled,
            isToolLayer,
            params.useLayerAppearance === true,
            params.maskVisibility,
          );
        }
        if (needsLayerContext) {
          ctx.restore();
        }
      }
    }

    if (
      showPreview &&
      previewData &&
      !(toolOverlay.type === 'node-edit' && toolOverlay.suspendPreview)
    ) {
      this.renderPreview(ctx, previewData, layers, previewViewportForWorkspace(vp, workspace));
    }

    if (params.flashedLayerId) {
      const flashedObjects = objects.filter((o) => o.layer_id === params.flashedLayerId);
      for (const obj of flashedObjects) {
        const vb = obj.bounds;
        const tlScreen = worldToScreen({ x: vb.min.x, y: vb.min.y }, vp);
        const brScreen = worldToScreen({ x: vb.max.x, y: vb.max.y }, vp);
        ctx.save();
        ctx.strokeStyle = '#facc15';
        ctx.lineWidth = 2;
        ctx.strokeRect(
          tlScreen.x,
          tlScreen.y,
          brScreen.x - tlScreen.x,
          brScreen.y - tlScreen.y,
        );
        ctx.restore();
      }
    }

    if (params.showLastPosition && params.laserPosition) {
      this.drawLaserPosition(ctx, params.laserPosition, vp, theme, params.laserMarkerTone ?? 'neutral');
    }

    drawRulers(ctx, workspace, vp, gridSpacingMm, theme, displayUnit, params.centeredCoordinates === true);

    if (showPreview) {
      this.drawPreviewBadge(
        ctx,
        vp,
        previewData,
        params.previewState,
        params.previewManualRefreshRequired,
      );
    }

    // Isolation shading is stable scene content. Keep it on the opaque base
    // canvas so overlay clears can never expose an
    // intermediate undimmed frame on Windows/WebView2.
    drawSelectionIsolationSpotlight(ctx, params.selectionIsolationObjectId, objects, vp);
  }

  render(params: RenderParams): void {
    this.beginProxyFrame();
    const { ctx } = this;
    const {
      workspace,
      objects,
      layers,
      selectedObjectIds,
      vp,
      gridVisible,
      gridSpacingMm,
      toolOverlay,
      previewData,
      showPreview,
    } = params;
    const theme = params.theme ?? DARK_THEME;
    const displayUnit = params.displayUnit ?? 'mm';
    const previewedLayerIds = new Set(
      showPreview && previewData
        ? previewData.layers
            .filter((layer) => layer.raster_regions.length > 0 || layer.vector_paths.length > 0)
            .map((layer) => layer.layer_id)
        : [],
    );

    // Apply antialiasing setting
    ctx.imageSmoothingEnabled = params.antialiasing !== false;

    // 1. Clear background
    ctx.fillStyle = theme.canvasBg;
    ctx.fillRect(0, 0, vp.canvasWidth, vp.canvasHeight);

    // 2. Bed boundary
    drawBed(ctx, workspace, vp, theme);

    // 3. Grid (on top of bed fill)
    if (gridVisible) {
      drawGrid(ctx, workspace, vp, gridSpacingMm, theme, displayUnit, params.centeredCoordinates === true);
    }
    drawCylinderBand(ctx, params.cylinderBand, workspace, vp, theme);

    // 4. Camera overlay, and the area a pattern line-up measured
    this.drawCameraOverlay(ctx, params.cameraOverlay, vp);
    this.drawCameraMeasuredArea(ctx, params.cameraMeasuredArea, workspace, vp);

    // 5. Origin crosshair
    if (params.showOrigin !== false) drawOrigin(ctx, workspace, vp, theme);

    // 6. Objects (layer stack first, then z-order within each visible layer)
    const layerMap = new Map(layers.map((l) => [l.id, l]));
    const skipId = params.skipObjectId;
    const meshPreviewObjectIds = toolOverlay.type === 'mesh-deform' && toolOverlay.previewActive
      ? new Set(toolOverlay.previewObjects
          ?.filter((preview) => !preview.outlineOnly)
          .map((preview) => preview.objectId) ?? [])
      : null;
    const visibleObjects = sortObjectsForLayerStack(objects
      .filter((obj) => {
        if (!obj.visible) return false;
        if (meshPreviewObjectIds?.has(obj.id)) return false;
        if (skipId && obj.id === skipId) return false;
        const layer = layerMap.get(obj.layer_id);
        if (layer && previewedLayerIds.has(layer.id)) return false;
        return layer?.visible !== false; // Show OFF hides completely
      }), layers);
    const objectsByLayer = new Map<string, ProjectObject[]>();
    for (const object of visibleObjects) {
      const layerObjects = objectsByLayer.get(object.layer_id);
      if (layerObjects) layerObjects.push(object);
      else objectsByLayer.set(object.layer_id, [object]);
    }
    const compoundFillIdsByLayer = new Map<string, Set<string>>();

    for (const obj of visibleObjects) {
      const layer = layerMap.get(obj.layer_id);
      if (layer) {
        const isToolLayer = layer.is_tool_layer === true;
        const layerDisabled = layer.enabled === false;
        const filled = params.useLayerAppearance
          ? layerUsesFilledAppearance(layer)
          : params.filledRendering === true;
        const fillOpacity = params.useLayerAppearance && filled ? layerFillOpacity(layer) : 1;
        let compoundFillIds = compoundFillIdsByLayer.get(layer.id);
        if (!compoundFillIds) {
          compoundFillIds = filled
            ? this.drawLayerCompoundFill(
                ctx,
                layer,
                objectsByLayer.get(layer.id) ?? [],
                objects,
                vp,
                fillOpacity,
                toolOverlay,
              )
            : new Set();
          compoundFillIdsByLayer.set(layer.id, compoundFillIds);
        }
        const objectFilled = filled && !compoundFillIds.has(obj.id);

        // Resolve VirtualClone: follow chain to find real source geometry
        if (obj.data.type === 'virtual_clone') {
          const cloneData = obj.data;
          let sourceObj = objects.find((o) => o.id === cloneData.source_id);
          // Follow clone chain — depth limit matches backend resolve_clone (depth > 10)
          let depth = 0;
          while (sourceObj && sourceObj.data.type === 'virtual_clone' && depth <= 10) {
            const cloneData = sourceObj.data;
            sourceObj = objects.find((o) => o.id === cloneData.source_id);
            depth++;
          }
          if (sourceObj && sourceObj.data.type !== 'virtual_clone') {
            const resolved = {
              ...sourceObj,
              id: obj.id,
              bounds: obj.bounds,
              transform: obj.transform,
              layer_id: obj.layer_id,
            };
            if (this.isObjectCulled(resolved, vp)) {
              continue;
            }
            this.ensureBarcodePathData(resolved);
            ctx.save();
            if (layerDisabled) ctx.globalAlpha *= 0.3;
            ctx.globalAlpha *= fillOpacity;
            ctx.globalAlpha *= 0.6;
            ctx.setLineDash([4, 4]);
            const usedProxy =
              resolved.data.type === 'vector_path' &&
              this.shouldUseVectorProxy(resolved, params.interactionState) &&
              this.drawVectorProxy(ctx, resolved, layer.color_tag, vp, objectFilled);
            if (!usedProxy) {
              this.drawObjectWithRasterMasks(
                ctx,
                resolved,
                layer,
                vp,
                objects,
                theme,
                objectFilled,
                isToolLayer,
                params.useLayerAppearance === true,
                params.maskVisibility,
              );
            }
            ctx.restore();
          }
          continue;
        }

        // During node editing, draw the actively edited object using in-flight
        // editable paths so the path line follows node/handle drags in real-time
        // Preload barcode path data if needed
        if (obj.data.type === 'barcode') {
          this.ensureBarcodePathData(obj);
        }

        if (
          toolOverlay.type === 'node-edit' &&
          toolOverlay.objectId === obj.id
        ) {
          const needsLayerContext = isToolLayer || layerDisabled || fillOpacity < 1;
          if (needsLayerContext) {
            ctx.save();
            if (layerDisabled) ctx.globalAlpha *= 0.3;
            ctx.globalAlpha *= fillOpacity;
            if (isToolLayer) {
              ctx.globalAlpha *= 0.6;
              ctx.setLineDash([8, 4]);
            }
          }
          drawEditableVectorPath(
            ctx,
            toolOverlay.paths,
            layer.color_tag,
            vp,
            toolOverlay.nodeToWorld,
            objectFilled,
          );
          if (needsLayerContext) {
            ctx.restore();
          }
        } else {
          if (this.isObjectCulled(obj, vp)) {
            continue;
          }
          const needsLayerContext = layerDisabled || fillOpacity < 1;
          if (needsLayerContext) {
            ctx.save();
            if (layerDisabled) ctx.globalAlpha *= 0.3;
            ctx.globalAlpha *= fillOpacity;
          }
          const usedProxy =
            obj.data.type === 'vector_path' &&
            this.shouldUseVectorProxy(obj, params.interactionState) &&
            this.drawVectorProxy(ctx, obj, layer.color_tag, vp, objectFilled);
          if (!usedProxy) {
            this.drawObjectWithRasterMasks(
              ctx,
              obj,
              layer,
              vp,
              objects,
              theme,
              objectFilled,
              isToolLayer,
              params.useLayerAppearance === true,
              params.maskVisibility,
            );
          }
          if (needsLayerContext) {
            ctx.restore();
          }
        }
      }
    }

    // 5b. Preview overlay (after objects, before selection)
    if (
      showPreview &&
      previewData &&
      !(toolOverlay.type === 'node-edit' && toolOverlay.suspendPreview)
    ) {
      this.renderPreview(ctx, previewData, layers, previewViewportForWorkspace(vp, workspace));
    }

    drawSelectionIsolationSpotlight(ctx, params.selectionIsolationObjectId, objects, vp);

    // 6. Selection highlights and handles (skip object being text-edited)
    const selectedObjects = toolOverlay.type === 'mesh-deform' && toolOverlay.previewActive
      ? []
      : objects.filter(
          (o) => selectedObjectIds.includes(o.id)
            && o.id !== skipId
            && isObjectVisibleInLayerStack(o, layers),
        );
    if (selectedObjects.length > 0) {
      const selectionLocks = toolOverlay.type === 'mesh-deform'
        ? { move_enabled: false, size_enabled: false, rotate_enabled: false, shear_enabled: false }
        : params.transformLocks;
      drawSelectionHighlight(
        ctx,
        selectedObjects,
        vp,
        theme,
        selectionLocks,
        objects,
      );
    }

    // 6b. M4 flash overlay — transient gold outline on every object of the flashed layer.
    // Frontend-only; never mutates project state and never changes selection.
    if (params.flashedLayerId) {
      const flashedObjects = objects.filter((o) => o.layer_id === params.flashedLayerId);
      for (const obj of flashedObjects) {
        const vb = obj.bounds;
        const tlScreen = worldToScreen({ x: vb.min.x, y: vb.min.y }, vp);
        const brScreen = worldToScreen({ x: vb.max.x, y: vb.max.y }, vp);
        ctx.save();
        ctx.strokeStyle = '#facc15'; // amber-400 — visually distinct from selection
        ctx.lineWidth = 2;
        ctx.strokeRect(
          tlScreen.x,
          tlScreen.y,
          brScreen.x - tlScreen.x,
          brScreen.y - tlScreen.y,
        );
        ctx.restore();
      }
    }

    // 7. Tool overlay
    switch (toolOverlay.type) {
      case 'rubber-band':
        drawRubberBand(ctx, toolOverlay.startScreen, toolOverlay.endScreen, toolOverlay.crossing, theme);
        drawRubberBandCandidates(ctx, toolOverlay, objects, vp, theme);
        break;
      case 'selection-feedback':
        drawSelectionFeedback(ctx, toolOverlay, objects, vp, selectedObjectIds);
        break;
      case 'text-box-preview': {
        drawTextBoxPreview(ctx, toolOverlay, vp, displayUnit);
        break;
      }
      case 'shape-preview': {
        // Convert with the CURRENT viewport so mid-draw zoom/pan keeps the
        // preview at true world size.
        const previewStart = worldToScreen(toolOverlay.startWorld, vp);
        const previewEnd = worldToScreen(toolOverlay.endWorld, vp);
        if (toolOverlay.kind === 'polygon' && toolOverlay.sides) {
          drawPolygonPreview(ctx, previewStart, previewEnd, toolOverlay.sides);
        } else if (toolOverlay.kind === 'star' && toolOverlay.sides) {
          drawStarPreview(
            ctx,
            previewStart,
            previewEnd,
            toolOverlay.sides,
            toolOverlay.bulge,
            toolOverlay.ratio,
            toolOverlay.dualRadius ?? false,
            toolOverlay.ratio2,
          );
        } else {
          drawShapePreview(
            ctx,
            previewStart,
            previewEnd,
            toolOverlay.kind as 'rectangle' | 'ellipse',
            toolOverlay.cornerRadius,
          );
        }
        break;
      }
      case 'node-edit':
        if (toolOverlay.hoveredSegment) {
          drawHoveredSegment(
            ctx,
            toolOverlay.paths,
            toolOverlay.hoveredSegment.nodeId,
            toolOverlay.hoveredSegment.t,
            vp,
            toolOverlay.nodeToWorld,
          );
        }
        if (toolOverlay.selectionRect) {
          drawRubberBand(
            ctx,
            toolOverlay.selectionRect.startScreen,
            toolOverlay.selectionRect.endScreen,
            toolOverlay.selectionRect.crossing,
            theme,
          );
        }
        if (toolOverlay.selectionLasso) {
          drawLasso(ctx, toolOverlay.selectionLasso.points, theme);
        }
        drawNodeHandles(
          ctx,
          toolOverlay.paths,
          toolOverlay.selectedTargets,
          vp,
          toolOverlay.nodeToWorld,
          toolOverlay.joinTargetNodeId,
        );
        break;
      case 'snap-guides':
        this.drawSnapGuides(ctx, toolOverlay.guides, vp, theme);
        break;
      case 'ruler-guide-preview':
        this.drawSnapGuides(
          ctx,
          [{ axis: toolOverlay.axis === 'vertical' ? 'x' : 'y', value: toolOverlay.value }],
          vp,
          theme,
        );
        break;
      case 'offset-preview':
        this.drawOffsetPreview(ctx, toolOverlay.paths, vp, toolOverlay.translation);
        break;
      case 'measure-line':
        drawMeasureLine(
          ctx,
          toolOverlay.startScreen,
          toolOverlay.endScreen,
          toolOverlay.distanceMm,
          toolOverlay.angleDeg,
          displayUnit,
        );
        break;
      case 'measure-inspection':
        this.drawMeasureInspection(ctx, toolOverlay, params, displayUnit, theme);
        break;
      case 'trim-preview':
        drawTrimPreview(ctx, toolOverlay.segmentScreenPoints);
        break;
      case 'pen-preview':
        drawPenPreview(ctx, toolOverlay, vp);
        break;
      case 'tab-markers':
        drawTabMarkers(
          ctx,
          toolOverlay.markers.map((m) => ({
            screen: worldToScreen({ x: m.worldX, y: m.worldY }, vp),
            hovered: m.hovered,
          })),
        );
        break;
      case 'radius-corners':
        drawRadiusCornerMarkers(
          ctx,
          toolOverlay.markers.map((m) => ({
            screen: worldToScreen({ x: m.worldX, y: m.worldY }, vp),
            hovered: m.hovered,
            alreadyFilleted: m.alreadyFilleted,
          })),
        );
        break;
      case 'start-point-pick':
        drawStartPointOverlay(
          ctx,
          toolOverlay.vertices.map((v) => ({
            screenX: worldToScreen({ x: v.worldX, y: v.worldY }, vp).x,
            screenY: worldToScreen({ x: v.worldX, y: v.worldY }, vp).y,
            isStart: v.isStart,
            subpathClosed: v.subpathClosed,
          })),
          toolOverlay.subpathArrows.map((a) => {
            const from = worldToScreen({ x: a.fromX, y: a.fromY }, vp);
            const to = worldToScreen({ x: a.toX, y: a.toY }, vp);
            return { fromX: from.x, fromY: from.y, toX: to.x, toY: to.y, isCustom: a.isCustom };
          }),
          toolOverlay.hoveredIndex,
        );
        break;
      case 'mesh-deform':
        if (!toolOverlay.previewActive) {
          drawMeshDeformOverlay(
            ctx,
            toolOverlay.handles.map((handle) => ({
              screen: worldToScreen({ x: handle.worldX, y: handle.worldY }, vp),
              active: handle.active,
              hovered: handle.hovered,
            })),
            toolOverlay.gridSize,
          );
        }
        break;
      case 'camera-overlay-adjust':
        this.drawCameraOverlayAdjustHandles(
          ctx,
          toolOverlay.widthPx,
          toolOverlay.heightPx,
          toolOverlay.transform,
          vp,
        );
        break;
      case 'none':
        break;
    }

    // 7b. Persistent tab markers (always-visible on objects with tabs)
    if (params.persistentTabMarkers && params.persistentTabMarkers.length > 0) {
      drawTabMarkers(
        ctx,
        params.persistentTabMarkers.map((m) => ({
          screen: worldToScreen({ x: m.worldX, y: m.worldY }, vp),
          hovered: false,
        })),
      );
    }

    // 8. Laser last position marker
    if (params.showLastPosition && params.laserPosition) {
      this.drawLaserPosition(ctx, params.laserPosition, vp, theme, params.laserMarkerTone ?? 'neutral');
    }

    // 9. Rulers (on top of everything except badge)
    drawRulers(ctx, workspace, vp, gridSpacingMm, theme, displayUnit, params.centeredCoordinates === true);

    // 10. Preview mode badge
    if (showPreview) {
      this.drawPreviewBadge(
        ctx,
        vp,
        previewData,
        params.previewState,
        params.previewManualRefreshRequired,
      );
    }
  }

  renderBaseScene(params: RenderParams): void {
    this.beginProxyFrame();
    measureCanvasPerf('base-render', () => {
      const { ctx } = this;
      const {
        objects,
        layers,
        vp,
        previewData,
        showPreview,
      } = params;
      const theme = params.theme ?? DARK_THEME;
      const displayUnit = params.displayUnit ?? 'mm';
      const previewedLayerIds = new Set(
        showPreview && previewData
          ? previewData.layers
              .filter((layer) => layer.raster_regions.length > 0 || layer.vector_paths.length > 0)
              .map((layer) => layer.layer_id)
          : [],
      );

      ctx.imageSmoothingEnabled = params.antialiasing !== false;
      const layerMap = new Map(layers.map((l) => [l.id, l]));
      const skipId = params.skipObjectId;
      const meshPreviewObjectIds = params.toolOverlay.type === 'mesh-deform'
        && params.toolOverlay.previewActive
        ? new Set(params.toolOverlay.previewObjects
            ?.filter((preview) => !preview.outlineOnly)
            .map((preview) => preview.objectId) ?? [])
        : null;
      const visibleObjects = sortObjectsForLayerStack(objects
        .filter((obj) => {
          if (!obj.visible) return false;
          if (meshPreviewObjectIds?.has(obj.id)) return false;
          if (skipId && obj.id === skipId) return false;
          const layer = layerMap.get(obj.layer_id);
          if (layer && previewedLayerIds.has(layer.id)) return false;
          return layer?.visible !== false;
        }), layers);
      const currentSnapshots = this.buildBaseObjectSnapshots(visibleObjects, objects, vp);
      const currentSignature = this.getBaseSceneSignature(params, previewedLayerIds);
      const canUseDirtyRect =
        !this.shouldForceFullBaseRedraw() &&
        currentSignature !== null &&
        this.lastBaseSceneSignature === currentSignature;
      const dirtyRect = canUseDirtyRect
        ? this.computeDirtyBaseRect(currentSnapshots, this.lastBaseObjectSnapshots, vp)
        : null;

      if (canUseDirtyRect && dirtyRect) {
        ctx.save();
        ctx.beginPath();
        ctx.rect(
          dirtyRect.minX,
          dirtyRect.minY,
          dirtyRect.maxX - dirtyRect.minX,
          dirtyRect.maxY - dirtyRect.minY,
        );
        ctx.clip();
        // drawBaseSceneContents starts with an opaque canvas fill. Clearing the
        // visible canvas first is redundant and can expose a transparent frame
        // to the Windows compositor while objects are moving.
        this.drawBaseSceneContents(params, visibleObjects, theme, displayUnit, dirtyRect);
        ctx.restore();
      } else {
        this.drawBaseSceneContents(params, visibleObjects, theme, displayUnit);
      }

      this.lastBaseSceneSignature = currentSignature;
      this.lastBaseObjectSnapshots = currentSnapshots;
    });
  }

  renderToolOverlay(params: RenderParams, clear = true): void {
    measureCanvasPerf('overlay-render', () => {
      const { ctx } = this;
      const { objects, selectedObjectIds, vp, toolOverlay } = params;
      const theme = params.theme ?? DARK_THEME;
      const displayUnit = params.displayUnit ?? 'mm';
      const skipId = params.skipObjectId;

      if (clear) {
        if (ctx.canvas && (ctx.canvas.width > vp.canvasWidth || ctx.canvas.height > vp.canvasHeight)) {
          ctx.save();
          ctx.setTransform(1, 0, 0, 1, 0, 0);
          ctx.clearRect(0, 0, ctx.canvas.width, ctx.canvas.height);
          ctx.restore();
        } else {
          ctx.clearRect(0, 0, vp.canvasWidth, vp.canvasHeight);
        }
      }

      const selectedObjects = toolOverlay.type === 'mesh-deform' && toolOverlay.previewActive
        ? []
        : objects.filter(
            (o) => selectedObjectIds.includes(o.id)
              && o.id !== skipId
              && isObjectVisibleInLayerStack(o, params.layers),
          );
      if (selectedObjects.length > 0) {
        const selectionLocks = toolOverlay.type === 'mesh-deform'
          ? { move_enabled: false, size_enabled: false, rotate_enabled: false, shear_enabled: false }
          : params.transformLocks;
        drawSelectionHighlight(
          ctx,
          selectedObjects,
          vp,
          theme,
          selectionLocks,
          objects,
        );
      }

      switch (toolOverlay.type) {
      case 'rubber-band':
        drawRubberBand(ctx, toolOverlay.startScreen, toolOverlay.endScreen, toolOverlay.crossing, theme);
        drawRubberBandCandidates(ctx, toolOverlay, objects, vp, theme);
        break;
      case 'selection-feedback':
        drawSelectionFeedback(ctx, toolOverlay, objects, vp, selectedObjectIds);
        break;
      case 'text-box-preview':
        drawTextBoxPreview(ctx, toolOverlay, vp, displayUnit);
        break;
      case 'shape-preview': {
        // Convert with the CURRENT viewport so mid-draw zoom/pan keeps the
        // preview at true world size.
        const previewStart = worldToScreen(toolOverlay.startWorld, vp);
        const previewEnd = worldToScreen(toolOverlay.endWorld, vp);
        if (toolOverlay.kind === 'polygon' && toolOverlay.sides) {
          drawPolygonPreview(ctx, previewStart, previewEnd, toolOverlay.sides);
        } else if (toolOverlay.kind === 'star' && toolOverlay.sides) {
          drawStarPreview(
            ctx,
            previewStart,
            previewEnd,
            toolOverlay.sides,
            toolOverlay.bulge,
            toolOverlay.ratio,
            toolOverlay.dualRadius ?? false,
            toolOverlay.ratio2,
          );
        } else {
          drawShapePreview(
            ctx,
            previewStart,
            previewEnd,
            toolOverlay.kind as 'rectangle' | 'ellipse',
            toolOverlay.cornerRadius,
          );
        }
        break;
      }
      case 'node-edit':
        if (toolOverlay.hoveredSegment) {
          drawHoveredSegment(
            ctx,
            toolOverlay.paths,
            toolOverlay.hoveredSegment.nodeId,
            toolOverlay.hoveredSegment.t,
            vp,
            toolOverlay.nodeToWorld,
          );
        }
        if (toolOverlay.selectionRect) {
          drawRubberBand(
            ctx,
            toolOverlay.selectionRect.startScreen,
            toolOverlay.selectionRect.endScreen,
            toolOverlay.selectionRect.crossing,
            theme,
          );
        }
        if (toolOverlay.selectionLasso) {
          drawLasso(ctx, toolOverlay.selectionLasso.points, theme);
        }
        drawNodeHandles(
          ctx,
          toolOverlay.paths,
          toolOverlay.selectedTargets,
          vp,
          toolOverlay.nodeToWorld,
          toolOverlay.joinTargetNodeId,
        );
        break;
      case 'snap-guides':
        this.drawSnapGuides(ctx, toolOverlay.guides, vp, theme);
        break;
      case 'ruler-guide-preview':
        this.drawSnapGuides(
          ctx,
          [{ axis: toolOverlay.axis === 'vertical' ? 'x' : 'y', value: toolOverlay.value }],
          vp,
          theme,
        );
        break;
      case 'offset-preview':
        this.drawOffsetPreview(ctx, toolOverlay.paths, vp, toolOverlay.translation);
        break;
      case 'measure-line':
        drawMeasureLine(
          ctx,
          toolOverlay.startScreen,
          toolOverlay.endScreen,
          toolOverlay.distanceMm,
          toolOverlay.angleDeg,
          displayUnit,
        );
        break;
      case 'measure-inspection':
        this.drawMeasureInspection(ctx, toolOverlay, params, displayUnit, theme);
        break;
      case 'trim-preview':
        drawTrimPreview(ctx, toolOverlay.segmentScreenPoints);
        break;
      case 'pen-preview':
        drawPenPreview(ctx, toolOverlay, vp);
        break;
      case 'tab-markers':
        drawTabMarkers(
          ctx,
          toolOverlay.markers.map((m) => ({
            screen: worldToScreen({ x: m.worldX, y: m.worldY }, vp),
            hovered: m.hovered,
          })),
        );
        break;
      case 'radius-corners':
        drawRadiusCornerMarkers(
          ctx,
          toolOverlay.markers.map((m) => ({
            screen: worldToScreen({ x: m.worldX, y: m.worldY }, vp),
            hovered: m.hovered,
            alreadyFilleted: m.alreadyFilleted,
          })),
        );
        break;
      case 'start-point-pick':
        drawStartPointOverlay(
          ctx,
          toolOverlay.vertices.map((v) => ({
            screenX: worldToScreen({ x: v.worldX, y: v.worldY }, vp).x,
            screenY: worldToScreen({ x: v.worldX, y: v.worldY }, vp).y,
            isStart: v.isStart,
            subpathClosed: v.subpathClosed,
          })),
          toolOverlay.subpathArrows.map((a) => {
            const from = worldToScreen({ x: a.fromX, y: a.fromY }, vp);
            const to = worldToScreen({ x: a.toX, y: a.toY }, vp);
            return { fromX: from.x, fromY: from.y, toX: to.x, toY: to.y, isCustom: a.isCustom };
          }),
          toolOverlay.hoveredIndex,
        );
        break;
      case 'mesh-deform':
        this.drawMeshDeformLivePreview(ctx, toolOverlay, params);
        drawMeshDeformOverlay(
          ctx,
          toolOverlay.handles.map((handle) => ({
            screen: worldToScreen({ x: handle.worldX, y: handle.worldY }, vp),
            active: handle.active,
            hovered: handle.hovered,
          })),
          toolOverlay.gridSize,
        );
        break;
      case 'camera-overlay-adjust':
        this.drawCameraOverlayAdjustHandles(
          ctx,
          toolOverlay.widthPx,
          toolOverlay.heightPx,
          toolOverlay.transform,
          vp,
        );
        break;
      case 'none':
        break;
      }

      if (params.persistentTabMarkers && params.persistentTabMarkers.length > 0) {
        drawTabMarkers(
          ctx,
          params.persistentTabMarkers.map((m) => ({
            screen: worldToScreen({ x: m.worldX, y: m.worldY }, vp),
            hovered: false,
          })),
        );
      }
    });
  }

  private drawMeshDeformLivePreview(
    ctx: CanvasRenderingContext2D,
    overlay: Extract<ToolOverlay, { type: 'mesh-deform' }>,
    params: RenderParams,
  ): void {
    if (
      !overlay.previewActive
      || !overlay.sourceBounds
      || !overlay.previewObjects
      || overlay.previewObjects.length === 0
    ) return;

    const layerMap = new Map(params.layers.map((layer) => [layer.id, layer]));
    const handles = overlay.handles.map((handle) => ({ x: handle.worldX, y: handle.worldY }));
    for (const preview of overlay.previewObjects) {
      const layer = layerMap.get(preview.layerId);
      if (!layer || layer.visible === false) continue;
      const path = new Path2D();
      for (const sourcePath of preview.paths) {
        if (sourcePath.points.length < 2) continue;
        const first = worldToScreen(mapMeshDeformPoint(
          sourcePath.points[0],
          overlay.sourceBounds,
          handles,
          overlay.gridSize,
          overlay.gridSize === 2,
        ), params.vp);
        path.moveTo(first.x, first.y);
        for (let index = 1; index < sourcePath.points.length; index++) {
          const screen = worldToScreen(mapMeshDeformPoint(
            sourcePath.points[index],
            overlay.sourceBounds,
            handles,
            overlay.gridSize,
            overlay.gridSize === 2,
          ), params.vp);
          path.lineTo(screen.x, screen.y);
        }
        if (sourcePath.closed) path.closePath();
      }

      const filled = !preview.outlineOnly
        && (params.useLayerAppearance
          ? layerUsesFilledAppearance(layer)
          : params.filledRendering === true);
      ctx.save();
      ctx.strokeStyle = layer.color_tag;
      ctx.fillStyle = layer.color_tag;
      ctx.lineWidth = 1.5;
      ctx.globalAlpha = layer.enabled === false ? 0.3 : 1;
      if (filled) {
        ctx.globalAlpha *= params.useLayerAppearance ? layerFillOpacity(layer) : 1;
        ctx.fill(path, 'evenodd');
      }
      ctx.stroke(path);
      ctx.restore();
    }
  }

  private drawPreviewBadge(
    ctx: CanvasRenderingContext2D,
    vp: ViewportParams,
    previewData?: PreviewData | null,
    previewState?: PreviewState,
    previewManualRefreshRequired?: boolean,
  ): void {
    const hasData = previewData != null && previewData.layers.length > 0;
    const label = previewState === 'generating'
      ? 'PREVIEW (loading)'
      : previewState === 'error'
        ? 'PREVIEW (failed)'
        : previewManualRefreshRequired
          ? 'PREVIEW (refresh)'
          : previewState === 'stale'
            ? 'PREVIEW (stale)'
            : hasData
              ? 'PREVIEW'
              : 'PREVIEW (empty)';

    ctx.save();
    ctx.font = 'bold 11px system-ui, sans-serif';
    const metrics = ctx.measureText(label);
    const padH = 8;
    const padV = 4;
    const badgeW = metrics.width + padH * 2;
    const badgeH = 16 + padV * 2;
    const x = vp.canvasWidth - badgeW - 8;
    const y = 8;
    const r = 4;

    // Rounded rect background
    ctx.beginPath();
    ctx.moveTo(x + r, y);
    ctx.lineTo(x + badgeW - r, y);
    ctx.arcTo(x + badgeW, y, x + badgeW, y + r, r);
    ctx.lineTo(x + badgeW, y + badgeH - r);
    ctx.arcTo(x + badgeW, y + badgeH, x + badgeW - r, y + badgeH, r);
    ctx.lineTo(x + r, y + badgeH);
    ctx.arcTo(x, y + badgeH, x, y + badgeH - r, r);
    ctx.lineTo(x, y + r);
    ctx.arcTo(x, y, x + r, y, r);
    ctx.closePath();

    ctx.fillStyle = previewState === 'generating'
      ? 'rgba(14, 165, 233, 0.9)'
      : previewState === 'error'
        ? 'rgba(220, 38, 38, 0.9)'
        : previewManualRefreshRequired
          ? 'rgba(245, 158, 11, 0.9)'
          : previewState === 'stale'
            ? 'rgba(234, 179, 8, 0.88)'
            : hasData
              ? 'rgba(255, 107, 107, 0.85)'
              : 'rgba(160, 160, 160, 0.85)';
    ctx.fill();

    // Text
    ctx.fillStyle = '#ffffff';
    ctx.textBaseline = 'middle';
    ctx.fillText(label, x + padH, y + badgeH / 2);
    ctx.restore();
  }

  private drawLaserPosition(
    ctx: CanvasRenderingContext2D,
    pos: Point2D,
    vp: ViewportParams,
    theme: CanvasTheme,
    tone: CanvasMarkerTone,
  ): void {
    drawLaserPositionMarker(ctx, worldToScreen(pos, vp), theme, tone);
  }

  private drawSnapGuides(
    ctx: CanvasRenderingContext2D,
    guides: { axis: 'x' | 'y'; value: number }[],
    vp: ViewportParams,
    theme: CanvasTheme,
  ): void {
    ctx.save();
    ctx.strokeStyle = theme.accent;
    ctx.lineWidth = 1;
    ctx.setLineDash([4, 4]);

    for (const guide of guides) {
      if (guide.axis === 'x') {
        // Vertical guide line
        const screenPt = worldToScreen({ x: guide.value, y: 0 }, vp);
        ctx.beginPath();
        ctx.moveTo(screenPt.x, 0);
        ctx.lineTo(screenPt.x, vp.canvasHeight);
        ctx.stroke();
      } else {
        // Horizontal guide line
        const screenPt = worldToScreen({ x: 0, y: guide.value }, vp);
        ctx.beginPath();
        ctx.moveTo(0, screenPt.y);
        ctx.lineTo(vp.canvasWidth, screenPt.y);
        ctx.stroke();
      }
    }

    ctx.restore();
  }

  /**
   * Draw the Offset dialog's live preview as dashed ghost polylines (world
   * coords → screen at the current viewport). No direction arrows — this is a
   * result preview, not a path-order indicator.
   */
  private drawOffsetPreview(
    ctx: CanvasRenderingContext2D,
    paths: { points: Point2D[]; closed: boolean }[],
    vp: ViewportParams,
    translation?: Point2D | null,
  ): void {
    ctx.save();
    ctx.strokeStyle = '#38bdf8';
    ctx.lineWidth = 1.5;
    ctx.globalAlpha = 0.9;
    ctx.setLineDash([5, 4]);

    for (const path of paths) {
      if (path.points.length < 2) continue;
      ctx.beginPath();
      const translateX = translation?.x ?? 0;
      const translateY = translation?.y ?? 0;
      const first = worldToScreen({
        x: path.points[0].x + translateX,
        y: path.points[0].y + translateY,
      }, vp);
      ctx.moveTo(first.x, first.y);
      for (let i = 1; i < path.points.length; i++) {
        const p = worldToScreen({
          x: path.points[i].x + translateX,
          y: path.points[i].y + translateY,
        }, vp);
        ctx.lineTo(p.x, p.y);
      }
      if (path.closed) ctx.closePath();
      ctx.stroke();
    }

    ctx.restore();
  }

  private renderPreview(
    ctx: CanvasRenderingContext2D,
    previewData: PreviewData,
    layers: Layer[],
    vp: ViewportParams,
  ): void {
    // Build color lookup from layer color_tag or fallback to defaults
    const layerColorMap = new Map<string, string>();
    layers.forEach((l, i) => {
      layerColorMap.set(l.id, l.color_tag || DEFAULT_LAYER_COLORS[i % DEFAULT_LAYER_COLORS.length]);
    });

    // Draw per-layer content
    for (const previewLayer of previewData.layers) {
      const color = layerColorMap.get(previewLayer.layer_id) ?? DEFAULT_LAYER_COLORS[0];
      const actualLayer = layers.find((layer) => layer.id === previewLayer.layer_id);
      const preferRunPreview = actualLayer?.entries.some(
        (entry) => entry.operation === 'fill' || entry.operation === 'offset_fill',
      ) ?? false;

      if (previewLayer.raster_regions.length > 0) {
        drawRasterPreview(
          ctx,
          previewLayer.raster_regions,
          color,
          vp,
          this.previewBitmapCache,
          preferRunPreview,
        );
      }
      if (previewLayer.vector_paths.length > 0) {
        drawVectorPreview(ctx, previewLayer.vector_paths, color, vp);
      }
    }

    // Draw travel moves
    if (previewData.travel_moves.length > 0) {
      drawTravelPreview(ctx, previewData.travel_moves, vp);
    }

    // Draw frame outline
    if (previewData.frame) {
      drawFramePreview(ctx, previewData.frame, vp);
    }
  }
}

/**
 * Bake a grayscale copy of the given source image onto an offscreen canvas
 * using direct ImageData luminance conversion. This avoids relying on
 * `ctx.filter = 'grayscale(...)'`, which some WebKit/WKWebView builds
 * implement inconsistently, and lets the main canvas render a stable
 * grayscale positioning proxy for color imports.
 */
function buildGrayscaleCanvas(img: HTMLImageElement): HTMLCanvasElement | null {
  const w = img.naturalWidth;
  const h = img.naturalHeight;
  if (w === 0 || h === 0) return null;

  const canvas = document.createElement('canvas');
  canvas.width = w;
  canvas.height = h;
  const gctx = canvas.getContext('2d');
  if (!gctx) return null;

  gctx.drawImage(img, 0, 0);

  try {
    const imageData = gctx.getImageData(0, 0, w, h);
    const data = imageData.data;
    for (let i = 0; i < data.length; i += 4) {
      // BT.601 luma weights — matches how most raster engraving pipelines
      // derive a single-channel intensity from RGB source pixels.
      const gray = Math.round(0.299 * data[i] + 0.587 * data[i + 1] + 0.114 * data[i + 2]);
      data[i] = gray;
      data[i + 1] = gray;
      data[i + 2] = gray;
    }
    gctx.putImageData(imageData, 0, 0);
  } catch {
    // If the canvas is tainted (e.g. a cross-origin image), fall back to
    // the untouched color draw rather than crashing. The source is always
    // a local blob URL in this app, so this should never fire in practice.
    return null;
  }

  return canvas;
}
