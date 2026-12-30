import type { CameraTone } from './cameraTone';
import type {
  CameraAlignment,
  CameraCalibration,
  CameraFrameHandle,
  CameraImageWarp,
  CameraOverlayState,
  SimilarityTransform,
} from '../types/camera';
import type { Point2D } from '../types/project';
import { pxPerMm, worldToScreen, type ViewportParams } from './ViewportTransform';

export const CAMERA_OVERLAY_HANDLE_SIZE_PX = 8;
export const CAMERA_OVERLAY_HANDLE_HIT_TOLERANCE_PX = 8;
export const CAMERA_OVERLAY_ROTATE_HANDLE_OFFSET_PX = 20;
export const CAMERA_OVERLAY_MIN_SCALE = 0.01;
export const CAMERA_OVERLAY_MAX_SCALE = 20;

export type CameraOverlayScaleHandle =
  | 'top_left'
  | 'top_right'
  | 'bottom_right'
  | 'bottom_left';

export type CameraOverlayHitTarget =
  | { type: 'move' }
  | { type: 'scale'; handle: CameraOverlayScaleHandle }
  | { type: 'rotate' };

export interface CameraOverlayHandleGeometry {
  corners: Array<{ id: CameraOverlayScaleHandle; screen: Point2D }>;
  rotation: Point2D;
  center: Point2D;
}

export interface CameraOverlayRenderParams {
  frameHandleId: string;
  sourceWidthPx: number;
  sourceHeightPx: number;
  widthPx: number;
  heightPx: number;
  imageWarp?: CameraImageWarp | null;
  transform: SimilarityTransform;
  opacity: number;
  /** Exposure and Shadows for the picture. Left out, it is drawn as taken. */
  tone?: CameraTone;
}

export interface CameraOverlayCanvasTransform {
  translateX: number;
  translateY: number;
  rotationRad: number;
  scale: number;
}

// Use the same inverse and convergence tolerance as PinholeLens::undistort_pixel.
function undistortPixel(point: Point2D, lens: NonNullable<CameraImageWarp['pinhole_lens']>): Point2D | null {
  const [fx, fy] = lens.focal_px;
  const [cx, cy] = lens.center_px;
  const [k1, k2, p1, p2, k3] = lens.distortion;
  if (!(fx > 0 && fy > 0 && Number.isFinite(fx) && Number.isFinite(fy))) return null;
  const dx = (point.x - cx) / fx;
  const dy = (point.y - cy) / fy;
  let x = dx;
  let y = dy;
  for (let i = 0; i < 64; i++) {
    const r2 = x * x + y * y;
    const radial = 1 + r2 * (k1 + r2 * (k2 + r2 * k3));
    if (!Number.isFinite(radial) || radial <= 0) return null;
    const tx = 2 * p1 * x * y + p2 * (r2 + 2 * x * x);
    const ty = p1 * (r2 + 2 * y * y) + 2 * p2 * x * y;
    if (Math.abs((x * radial + tx - dx) * fx) <= 1e-5 &&
        Math.abs((y * radial + ty - dy) * fy) <= 1e-5) {
      return { x: x * fx + cx, y: y * fy + cy };
    }
    x = (dx - tx) / radial;
    y = (dy - ty) / radial;
  }
  return null;
}

// Same inverse as FisheyeLens::undistort_pixel: returns the pinhole-equivalent pixel.
function undistortFisheyePixel(point: Point2D, lens: NonNullable<CameraImageWarp['fisheye_lens']>): Point2D | null {
  const [fx, fy] = lens.focal_px;
  const [cx, cy] = lens.center_px;
  const [k1, k2, k3, k4] = lens.distortion;
  if (!(fx > 0 && fy > 0 && Number.isFinite(fx) && Number.isFinite(fy))) return null;
  const dx = (point.x - cx) / fx;
  const dy = (point.y - cy) / fy;
  const rd = Math.hypot(dx, dy);
  if (!Number.isFinite(rd)) return null;
  if (rd < 1e-12) return { x: cx, y: cy };
  const maxTheta = (89 * Math.PI) / 180;
  let theta = rd;
  for (let i = 0; i < 64; i++) {
    const t2 = theta * theta;
    const residual = theta * (1 + t2 * (k1 + t2 * (k2 + t2 * (k3 + t2 * k4)))) - rd;
    const slope = 1 + t2 * (3 * k1 + t2 * (5 * k2 + t2 * (7 * k3 + t2 * 9 * k4)));
    if (!Number.isFinite(residual) || !Number.isFinite(slope) || slope <= 0) return null;
    if (Math.abs(residual * Math.max(fx, fy)) <= 1e-5) {
      if (theta < 0 || theta > maxTheta) return null;
      const r = Math.tan(theta);
      return { x: cx + (fx * r * dx) / rd, y: cy + (fy * r * dy) / rd };
    }
    theta -= residual / slope;
    if (theta < 0 || theta > maxTheta * 1.5) return null;
  }
  return null;
}

export function mapCameraPixelThroughWarp(
  point: Point2D,
  sourceWidthPx: number,
  sourceHeightPx: number,
  warp: CameraImageWarp,
): Point2D | null {
  if (sourceWidthPx <= 0 || sourceHeightPx <= 0) return null;
  const pixel = warp.pinhole_lens
    ? undistortPixel(point, warp.pinhole_lens)
    : warp.fisheye_lens
      ? undistortFisheyePixel(point, warp.fisheye_lens)
      : point;
  if (!pixel) return null;
  const x = (pixel.x * 2) / sourceWidthPx - 1;
  const y = (pixel.y * 2) / sourceHeightPx - 1;
  const radialDenominator = 1 + warp.radial_coefficient * (x * x + y * y);
  if (!Number.isFinite(radialDenominator) || radialDenominator <= 0.1) return null;
  const radialX = x / radialDenominator;
  const radialY = y / radialDenominator;
  const h = warp.homography;
  const projectiveDenominator = h[6] * radialX + h[7] * radialY + h[8];
  if (!Number.isFinite(projectiveDenominator) || Math.abs(projectiveDenominator) < 1e-8) {
    return null;
  }
  const outputX = (h[0] * radialX + h[1] * radialY + h[2]) / projectiveDenominator;
  const outputY = (h[3] * radialX + h[4] * radialY + h[5]) / projectiveDenominator;
  if (!Number.isFinite(outputX) || !Number.isFinite(outputY)) return null;
  return {
    x: ((outputX + 1) * warp.output_width_px) / 2,
    y: ((outputY + 1) * warp.output_height_px) / 2,
  };
}

function drawCameraWarpTriangle(
  context: CanvasRenderingContext2D,
  image: CanvasImageSource,
  sourceWidthPx: number,
  sourceHeightPx: number,
  source: [Point2D, Point2D, Point2D],
  destination: [Point2D, Point2D, Point2D],
): void {
  const [s0, s1, s2] = source;
  const denominator = s0.x * (s1.y - s2.y)
    + s1.x * (s2.y - s0.y)
    + s2.x * (s0.y - s1.y);
  if (Math.abs(denominator) < 1e-8) return;
  const solve = (v0: number, v1: number, v2: number) => ({
    x: (v0 * (s1.y - s2.y) + v1 * (s2.y - s0.y) + v2 * (s0.y - s1.y))
      / denominator,
    y: (v0 * (s2.x - s1.x) + v1 * (s0.x - s2.x) + v2 * (s1.x - s0.x))
      / denominator,
    offset: (v0 * (s1.x * s2.y - s2.x * s1.y)
      + v1 * (s2.x * s0.y - s0.x * s2.y)
      + v2 * (s0.x * s1.y - s1.x * s0.y)) / denominator,
  });
  const x = solve(destination[0].x, destination[1].x, destination[2].x);
  const y = solve(destination[0].y, destination[1].y, destination[2].y);

  context.save();
  context.beginPath();
  context.moveTo(destination[0].x, destination[0].y);
  context.lineTo(destination[1].x, destination[1].y);
  context.lineTo(destination[2].x, destination[2].y);
  context.closePath();
  context.clip();
  context.transform(x.x, y.x, x.y, y.y, x.offset, y.offset);
  context.drawImage(image, 0, 0, sourceWidthPx, sourceHeightPx);
  context.restore();
}

/**
 * Draw a camera picture with its lens and perspective correction applied.
 * `sourceWidthPx` and `sourceHeightPx` are the size the correction was made
 * for: a picture of another size with the same shape is stretched to it.
 * The result fills `warp`'s output size, in the context's own units.
 */
export function drawCorrectedCameraImage(
  context: CanvasRenderingContext2D,
  image: CanvasImageSource,
  sourceWidthPx: number,
  sourceHeightPx: number,
  warp: CameraImageWarp,
  columns = 40,
): void {
  const rows = Math.max(18, Math.round(columns * sourceHeightPx / sourceWidthPx));
  const vertices: Array<Array<Point2D | null>> = [];
  for (let row = 0; row <= rows; row += 1) {
    const sourceY = (row / rows) * sourceHeightPx;
    const vertexRow: Array<Point2D | null> = [];
    for (let column = 0; column <= columns; column += 1) {
      const sourceX = (column / columns) * sourceWidthPx;
      vertexRow.push(mapCameraPixelThroughWarp(
        { x: sourceX, y: sourceY }, sourceWidthPx, sourceHeightPx, warp,
      ));
    }
    vertices.push(vertexRow);
  }

  for (let row = 0; row < rows; row += 1) {
    const sourceTop = (row / rows) * sourceHeightPx;
    const sourceBottom = ((row + 1) / rows) * sourceHeightPx;
    for (let column = 0; column < columns; column += 1) {
      const sourceLeft = (column / columns) * sourceWidthPx;
      const sourceRight = ((column + 1) / columns) * sourceWidthPx;
      const topLeft = vertices[row][column];
      const topRight = vertices[row][column + 1];
      const bottomLeft = vertices[row + 1][column];
      const bottomRight = vertices[row + 1][column + 1];
      if (!topLeft || !topRight || !bottomLeft || !bottomRight) continue;
      drawCameraWarpTriangle(
        context, image, sourceWidthPx, sourceHeightPx,
        [
          { x: sourceLeft, y: sourceTop },
          { x: sourceRight, y: sourceTop },
          { x: sourceRight, y: sourceBottom },
        ],
        [topLeft, topRight, bottomRight],
      );
      drawCameraWarpTriangle(
        context, image, sourceWidthPx, sourceHeightPx,
        [
          { x: sourceLeft, y: sourceTop },
          { x: sourceRight, y: sourceBottom },
          { x: sourceLeft, y: sourceBottom },
        ],
        [topLeft, bottomRight, bottomLeft],
      );
    }
  }
}

export function mapCameraPixelToWorkspace(
  point: Point2D,
  transform: SimilarityTransform,
): Point2D {
  const rotationRad = (transform.rotation_deg * Math.PI) / 180;
  const cos = Math.cos(rotationRad);
  const sin = Math.sin(rotationRad);
  return {
    x: transform.scale * (cos * point.x - sin * point.y) + transform.translation_x,
    y: transform.scale * (sin * point.x + cos * point.y) + transform.translation_y,
  };
}

export function cameraOverlayWorkspaceCorners(
  widthPx: number,
  heightPx: number,
  transform: SimilarityTransform,
): Point2D[] {
  return [
    mapCameraPixelToWorkspace({ x: 0, y: 0 }, transform),
    mapCameraPixelToWorkspace({ x: widthPx, y: 0 }, transform),
    mapCameraPixelToWorkspace({ x: widthPx, y: heightPx }, transform),
    mapCameraPixelToWorkspace({ x: 0, y: heightPx }, transform),
  ];
}

export function cameraOverlayWorkspaceCenter(
  widthPx: number,
  heightPx: number,
  transform: SimilarityTransform,
): Point2D {
  return mapCameraPixelToWorkspace({ x: widthPx / 2, y: heightPx / 2 }, transform);
}

export function cameraOverlayScreenCorners(
  widthPx: number,
  heightPx: number,
  transform: SimilarityTransform,
  vp: ViewportParams,
): Point2D[] {
  return cameraOverlayWorkspaceCorners(widthPx, heightPx, transform).map((corner) =>
    worldToScreen(corner, vp),
  );
}

export function cameraOverlayCanvasTransform(
  transform: SimilarityTransform,
  vp: ViewportParams,
): CameraOverlayCanvasTransform {
  const origin = worldToScreen(
    { x: transform.translation_x, y: transform.translation_y },
    vp,
  );
  return {
    translateX: origin.x,
    translateY: origin.y,
    rotationRad: (transform.rotation_deg * Math.PI) / 180,
    scale: transform.scale * pxPerMm(vp.zoom),
  };
}

/** The galvo planner places the drawing center at the physical field center. */
export function cameraBedOffset(
  field: [number, number] | null | undefined,
  workspace: { bed_width_mm: number; bed_height_mm: number } | undefined,
): Point2D {
  return field && workspace
    ? { x: (workspace.bed_width_mm - field[0]) / 2, y: (workspace.bed_height_mm - field[1]) / 2 }
    : { x: 0, y: 0 };
}

export function offsetCameraTransform(transform: SimilarityTransform, dx: number, dy: number): SimilarityTransform {
  return { ...transform, translation_x: transform.translation_x + dx, translation_y: transform.translation_y + dy };
}

/** Where the camera picture sits on the work area, as the canvas places it. */
export interface CameraWorkAreaPlacement {
  /** The picture size the correction and placement were made for. */
  sourceWidthPx: number;
  sourceHeightPx: number;
  /** The size of the picture that `transform` places: corrected if `warp` is set. */
  pictureWidthPx: number;
  pictureHeightPx: number;
  warp: CameraImageWarp | null;
  /** From picture pixels to work area millimetres, the same as on the canvas. */
  transform: SimilarityTransform;
  bedWidthMm: number;
  bedHeightMm: number;
}

/**
 * True when a captured frame has the pixel dimensions the saved camera
 * alignment (or, when absent, calibration) was solved for. Mirrors the
 * backend check in `ops/camera.rs` (`frame_matches_saved_mapping`).
 */
export function frameMatchesSavedMapping(
  frame: Pick<CameraFrameHandle, 'width_px' | 'height_px'> | null | undefined,
  alignment: CameraAlignment | null | undefined,
  calibration: CameraCalibration | null | undefined,
): boolean {
  if (!frame) return false;
  if (alignment) {
    if (alignment.image_width_px == null && alignment.image_height_px == null) {
      return true;
    }
    return alignment.image_width_px === frame.width_px && alignment.image_height_px === frame.height_px;
  }
  if (calibration) {
    return calibration.image_width_px === frame.width_px && calibration.image_height_px === frame.height_px;
  }
  return false;
}

/**
 * The placement the canvas uses for the saved camera alignment, or null when
 * the camera has no saved placement or there is no work area.
 */
export function cameraWorkAreaPlacement({ overlay, alignment, calibration, workspace, preview }: {
  preview?: CameraAlignment | null;
  overlay: CameraOverlayState | null;
  alignment: CameraAlignment | null;
  calibration: CameraCalibration | null;
  workspace: { bed_width_mm: number; bed_height_mm: number } | null | undefined;
}): CameraWorkAreaPlacement | null {
  const savedAlignment = preview ?? overlay?.alignment ?? alignment;
  const saved = savedAlignment ?? overlay?.calibration ?? calibration;
  if (!saved?.transform || !workspace || workspace.bed_width_mm <= 0 || workspace.bed_height_mm <= 0) return null;
  const sourceWidthPx = saved.image_width_px ?? overlay?.frame?.width_px;
  const sourceHeightPx = saved.image_height_px ?? overlay?.frame?.height_px;
  if (!sourceWidthPx || !sourceHeightPx) return null;
  const warp = savedAlignment?.image_warp ?? null;
  const field = preview ? preview.centered_bed_mm : overlay?.centered_bed_mm ?? savedAlignment?.centered_bed_mm;
  const offset = cameraBedOffset(field, workspace);
  return {
    sourceWidthPx,
    sourceHeightPx,
    pictureWidthPx: warp?.output_width_px ?? sourceWidthPx,
    pictureHeightPx: warp?.output_height_px ?? sourceHeightPx,
    warp,
    transform: offsetCameraTransform(saved.transform, offset.x, offset.y),
    bedWidthMm: workspace.bed_width_mm,
    bedHeightMm: workspace.bed_height_mm,
  };
}

/**
 * Draw a camera picture as the canvas shows it on the work area, cut to the
 * work area, at `pxPerMm` context units per millimetre.
 */
export function drawCameraWorkArea(
  context: CanvasRenderingContext2D,
  image: CanvasImageSource,
  placement: CameraWorkAreaPlacement,
  pxPerMm: number,
  columns?: number,
): void {
  const { transform, warp } = placement;
  context.save();
  context.beginPath();
  context.rect(0, 0, placement.bedWidthMm * pxPerMm, placement.bedHeightMm * pxPerMm);
  context.clip();
  context.scale(pxPerMm, pxPerMm);
  context.translate(transform.translation_x, transform.translation_y);
  context.rotate((transform.rotation_deg * Math.PI) / 180);
  context.scale(transform.scale, transform.scale);
  if (warp) {
    drawCorrectedCameraImage(context, image, placement.sourceWidthPx, placement.sourceHeightPx, warp, columns);
  } else {
    context.drawImage(image, 0, 0, placement.pictureWidthPx, placement.pictureHeightPx);
  }
  context.restore();
}

export function fitCameraOverlayToWorkspace(
  widthPx: number,
  heightPx: number,
  workspace: { bed_width_mm: number; bed_height_mm: number },
): SimilarityTransform {
  if (
    widthPx <= 0 ||
    heightPx <= 0 ||
    workspace.bed_width_mm <= 0 ||
    workspace.bed_height_mm <= 0
  ) {
    return {
      scale: 1,
      rotation_deg: 0,
      translation_x: 0,
      translation_y: 0,
    };
  }

  const scale = Math.min(
    workspace.bed_width_mm / widthPx,
    workspace.bed_height_mm / heightPx,
  );
  return {
    scale,
    rotation_deg: 0,
    translation_x: (workspace.bed_width_mm - widthPx * scale) / 2,
    translation_y: (workspace.bed_height_mm - heightPx * scale) / 2,
  };
}

export function cameraOverlayScreenHandleGeometry(
  widthPx: number,
  heightPx: number,
  transform: SimilarityTransform,
  vp: ViewportParams,
): CameraOverlayHandleGeometry {
  const screenCorners = cameraOverlayScreenCorners(widthPx, heightPx, transform, vp);
  const center = worldToScreen(cameraOverlayWorkspaceCenter(widthPx, heightPx, transform), vp);
  const topMid = midpoint(screenCorners[0], screenCorners[1]);
  const outward = normalize({
    x: topMid.x - center.x,
    y: topMid.y - center.y,
  }) ?? { x: 0, y: -1 };
  return {
    corners: [
      { id: 'top_left', screen: screenCorners[0] },
      { id: 'top_right', screen: screenCorners[1] },
      { id: 'bottom_right', screen: screenCorners[2] },
      { id: 'bottom_left', screen: screenCorners[3] },
    ],
    rotation: {
      x: topMid.x + outward.x * CAMERA_OVERLAY_ROTATE_HANDLE_OFFSET_PX,
      y: topMid.y + outward.y * CAMERA_OVERLAY_ROTATE_HANDLE_OFFSET_PX,
    },
    center,
  };
}

export function hitTestCameraOverlayControls(
  point: Point2D,
  widthPx: number,
  heightPx: number,
  transform: SimilarityTransform,
  vp: ViewportParams,
): CameraOverlayHitTarget | null {
  const handles = cameraOverlayScreenHandleGeometry(widthPx, heightPx, transform, vp);
  const handleRadius =
    CAMERA_OVERLAY_HANDLE_SIZE_PX / 2 + CAMERA_OVERLAY_HANDLE_HIT_TOLERANCE_PX;

  if (distance(point, handles.rotation) <= handleRadius) {
    return { type: 'rotate' };
  }

  for (const handle of handles.corners) {
    if (
      Math.abs(point.x - handle.screen.x) <= handleRadius &&
      Math.abs(point.y - handle.screen.y) <= handleRadius
    ) {
      return { type: 'scale', handle: handle.id };
    }
  }

  const corners = handles.corners.map((handle) => handle.screen);
  return pointInPolygon(point, corners) ? { type: 'move' } : null;
}

export function translateCameraOverlayTransform(
  transform: SimilarityTransform,
  screenDx: number,
  screenDy: number,
  vp: ViewportParams,
): SimilarityTransform {
  const worldDx = (vp.xAxis === 'left' ? -screenDx : screenDx) / pxPerMm(vp.zoom);
  const worldDy = (vp.yAxis === 'up' ? -screenDy : screenDy) / pxPerMm(vp.zoom);
  return {
    ...transform,
    translation_x: transform.translation_x + worldDx,
    translation_y: transform.translation_y + worldDy,
  };
}

export function scaleCameraOverlayTransform(
  widthPx: number,
  heightPx: number,
  startTransform: SimilarityTransform,
  startScreen: Point2D,
  currentScreen: Point2D,
  vp: ViewportParams,
): SimilarityTransform {
  const centerScreen = worldToScreen(
    cameraOverlayWorkspaceCenter(widthPx, heightPx, startTransform),
    vp,
  );
  const startDistance = Math.max(distance(startScreen, centerScreen), 1);
  const currentDistance = Math.max(distance(currentScreen, centerScreen), 1);
  const nextScale = clamp(
    startTransform.scale * (currentDistance / startDistance),
    CAMERA_OVERLAY_MIN_SCALE,
    CAMERA_OVERLAY_MAX_SCALE,
  );
  return transformKeepingCameraCenter(widthPx, heightPx, startTransform, {
    scale: nextScale,
    rotation_deg: startTransform.rotation_deg,
  });
}

export function rotateCameraOverlayTransform(
  widthPx: number,
  heightPx: number,
  startTransform: SimilarityTransform,
  startScreen: Point2D,
  currentScreen: Point2D,
  vp: ViewportParams,
): SimilarityTransform {
  const centerScreen = worldToScreen(
    cameraOverlayWorkspaceCenter(widthPx, heightPx, startTransform),
    vp,
  );
  const startAngle = Math.atan2(startScreen.y - centerScreen.y, startScreen.x - centerScreen.x);
  const currentAngle = Math.atan2(
    currentScreen.y - centerScreen.y,
    currentScreen.x - centerScreen.x,
  );
  return transformKeepingCameraCenter(widthPx, heightPx, startTransform, {
    scale: startTransform.scale,
    rotation_deg: startTransform.rotation_deg + ((currentAngle - startAngle) * 180) / Math.PI,
  });
}

export function transformKeepingCameraCenter(
  widthPx: number,
  heightPx: number,
  startTransform: SimilarityTransform,
  next: Pick<SimilarityTransform, 'scale' | 'rotation_deg'>,
): SimilarityTransform {
  const centerPx = { x: widthPx / 2, y: heightPx / 2 };
  const centerWorkspace = mapCameraPixelToWorkspace(centerPx, startTransform);
  const rotatedCenter = rotateAndScale(centerPx, next.scale, next.rotation_deg);
  return {
    scale: next.scale,
    rotation_deg: next.rotation_deg,
    translation_x: centerWorkspace.x - rotatedCenter.x,
    translation_y: centerWorkspace.y - rotatedCenter.y,
  };
}

function rotateAndScale(point: Point2D, scale: number, rotationDeg: number): Point2D {
  const rotationRad = (rotationDeg * Math.PI) / 180;
  const cos = Math.cos(rotationRad);
  const sin = Math.sin(rotationRad);
  return {
    x: scale * (cos * point.x - sin * point.y),
    y: scale * (sin * point.x + cos * point.y),
  };
}

function midpoint(a: Point2D, b: Point2D): Point2D {
  return { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 };
}

function normalize(vector: Point2D): Point2D | null {
  const len = Math.hypot(vector.x, vector.y);
  if (len <= 0.000001) return null;
  return { x: vector.x / len, y: vector.y / len };
}

function distance(a: Point2D, b: Point2D): number {
  return Math.hypot(a.x - b.x, a.y - b.y);
}

function clamp(value: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, value));
}

function pointInPolygon(point: Point2D, polygon: Point2D[]): boolean {
  let inside = false;
  for (let i = 0, j = polygon.length - 1; i < polygon.length; j = i++) {
    const pi = polygon[i];
    const pj = polygon[j];
    const intersects =
      (pi.y > point.y) !== (pj.y > point.y) &&
      point.x < ((pj.x - pi.x) * (point.y - pi.y)) / (pj.y - pi.y) + pi.x;
    if (intersects) inside = !inside;
  }
  return inside;
}
