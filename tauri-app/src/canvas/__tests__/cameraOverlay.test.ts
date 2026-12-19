import { describe, expect, it } from 'vitest';
import {
  cameraBedOffset,
  cameraWorkAreaPlacement,
  drawCameraWorkArea,
  frameMatchesSavedMapping,
  offsetCameraTransform,
  cameraOverlayCanvasTransform,
  cameraOverlayScreenCorners,
  cameraOverlayScreenHandleGeometry,
  cameraOverlayWorkspaceCorners,
  fitCameraOverlayToWorkspace,
  hitTestCameraOverlayControls,
  mapCameraPixelToWorkspace,
  mapCameraPixelThroughWarp,
  rotateCameraOverlayTransform,
  scaleCameraOverlayTransform,
  translateCameraOverlayTransform,
} from '../cameraOverlay';
import { canvasToMachinePoint } from '../../utils/workspaceCoordinates';

describe('cameraOverlay geometry', () => {
  it('places the field at drawing center while retaining the editable bed transform', () => {
    const alignment = { scale: 0.1, rotation_deg: 0, translation_x: 5, translation_y: 8 };
    for (const [width, height] of [[170, 170], [400, 300], [90, 120]]) {
      const offset = cameraBedOffset([170, 170], { bed_width_mm: width, bed_height_mm: height });
      const display = offsetCameraTransform(alignment, offset.x, offset.y);
      expect(mapCameraPixelToWorkspace({ x: 800, y: 770 }, display)).toEqual({ x: width / 2, y: height / 2 });
      expect(offsetCameraTransform(display, -offset.x, -offset.y)).toEqual(alignment);
      expect(cameraBedOffset(null, { bed_width_mm: width, bed_height_mm: height })).toEqual({ x: 0, y: 0 });
    }
  });

  it('maps camera pixels through the saved similarity transform', () => {
    const transform = {
      scale: 0.5,
      rotation_deg: 90,
      translation_x: 10,
      translation_y: 20,
    };

    const point = mapCameraPixelToWorkspace({ x: 4, y: 8 }, transform);

    expect(point.x).toBeCloseTo(6);
    expect(point.y).toBeCloseTo(22);
  });

  it('maps source pixels through radial and projective correction', () => {
    const mapped = mapCameraPixelThroughWarp(
      { x: 100, y: 50 },
      200,
      100,
      {
        output_width_px: 400,
        output_height_px: 200,
        homography: [1, 0, 0.25, 0, 1, -0.2, 0, 0, 1],
        radial_coefficient: 0.3,
      },
    );

    expect(mapped).toEqual({ x: 250, y: 80 });
  });

  it('rectifies radial and tangential distortion about the saved optical center', () => {
    const mapped = mapCameraPixelThroughWarp({ x: 606.376, y: 196.42376 }, 800, 600, {
      output_width_px: 800, output_height_px: 600,
      homography: [1,0,0, 0,1,0, 0,0,1], radial_coefficient: 0,
      pinhole_lens: { focal_px: [500,490], center_px: [405,295], distortion: [0.07,-0.02,0.003,-0.004,0.01] },
    });
    expect(mapped?.x).toBeCloseTo(605, 4);
    expect(mapped?.y).toBeCloseTo(197, 4);
  });

  it('maps through a fisheye lens the same way the service does', () => {
    const warp = {
      output_width_px: 3264, output_height_px: 2448,
      homography: [1,0,0, 0,1,0, 0,0,1] as [number, number, number, number, number, number, number, number, number],
      radial_coefficient: 0,
      fisheye_lens: { focal_px: [900, 900] as [number, number], center_px: [1632, 1224] as [number, number], distortion: [0.02, -0.01, 0.003, -0.001] as [number, number, number, number] },
    };
    // Expected values are printed by FisheyeLens::undistort_pixel in beambench-common.
    const cases: Array<[[number, number], [number, number]]> = [
      [[1632, 1224], [1632, 1224]],
      [[2000, 1500], [2033.5987035777034, 1525.1990276832776]],
      [[2400, 1000], [2676.3745941575116, 919.3907433707257]],
      [[800, 600], [61.59989369978075, 46.19992027483545]],
      [[2200, 2000], [2570.302756810307, 2505.9065832478846]],
    ];
    for (const [[x, y], [ex, ey]] of cases) {
      const mapped = mapCameraPixelThroughWarp({ x, y }, 3264, 2448, warp);
      expect(mapped?.x).toBeCloseTo(ex, 4);
      expect(mapped?.y).toBeCloseTo(ey, 4);
    }
    // A ray past 89 degrees has no picture.
    expect(mapCameraPixelThroughWarp({ x: 300, y: 200 }, 3264, 2448, warp)).toBeNull();
  });

  it('maps overlay corners to predictable workspace and screen coordinates', () => {
    const transform = {
      scale: 0.2,
      rotation_deg: 0,
      translation_x: 10,
      translation_y: 15,
    };
    const vp = {
      offset: { x: 10, y: 15 },
      zoom: 100,
      canvasWidth: 200,
      canvasHeight: 100,
    };

    expect(cameraOverlayWorkspaceCorners(100, 50, transform)).toEqual([
      { x: 10, y: 15 },
      { x: 30, y: 15 },
      { x: 30, y: 25 },
      { x: 10, y: 25 },
    ]);
    expect(cameraOverlayScreenCorners(100, 50, transform, vp)).toEqual([
      { x: 100, y: 50 },
      { x: 140, y: 50 },
      { x: 140, y: 70 },
      { x: 100, y: 70 },
    ]);
    expect(cameraOverlayCanvasTransform(transform, vp)).toEqual({
      translateX: 100,
      translateY: 50,
      rotationRad: 0,
      scale: 0.4,
    });
  });

  it('fits a camera frame inside the workspace without stretching aspect ratio', () => {
    const transform = fitCameraOverlayToWorkspace(1280, 720, {
      bed_width_mm: 370,
      bed_height_mm: 360,
    });

    expect(transform.scale).toBeCloseTo(370 / 1280);
    expect(transform.translation_x).toBeCloseTo(0);
    expect(transform.translation_y).toBeCloseTo((360 - 720 * (370 / 1280)) / 2);
    expect(cameraOverlayWorkspaceCorners(1280, 720, transform)[2]).toEqual({
      x: 370,
      y: 284.0625,
    });
  });

  it('keeps fitted overlay corners consistent with bottom-left machine coordinates', () => {
    const workspace = {
      bed_width_mm: 200,
      bed_height_mm: 100,
      origin: 'bottom_left' as const,
    };
    const transform = fitCameraOverlayToWorkspace(100, 50, workspace);
    const [topLeft, , bottomRight, bottomLeft] = cameraOverlayWorkspaceCorners(100, 50, transform);

    expect(topLeft).toEqual({ x: 0, y: 0 });
    expect(bottomRight).toEqual({ x: 200, y: 100 });
    expect(canvasToMachinePoint(topLeft, workspace)).toEqual({ x: 0, y: 100 });
    expect(canvasToMachinePoint(bottomLeft, workspace)).toEqual({ x: 0, y: 0 });
  });

  it('hit-tests overlay body, scale handles, and rotation handle', () => {
    const transform = fitCameraOverlayToWorkspace(100, 50, {
      bed_width_mm: 200,
      bed_height_mm: 100,
    });
    const vp = {
      offset: { x: 100, y: 50 },
      zoom: 100,
      canvasWidth: 400,
      canvasHeight: 300,
    };
    const handles = cameraOverlayScreenHandleGeometry(100, 50, transform, vp);

    expect(hitTestCameraOverlayControls(handles.center, 100, 50, transform, vp)).toEqual({
      type: 'move',
    });
    expect(hitTestCameraOverlayControls(handles.corners[0].screen, 100, 50, transform, vp)).toEqual({
      type: 'scale',
      handle: 'top_left',
    });
    expect(hitTestCameraOverlayControls(handles.rotation, 100, 50, transform, vp)).toEqual({
      type: 'rotate',
    });
    expect(hitTestCameraOverlayControls({ x: 0, y: 0 }, 100, 50, transform, vp)).toBeNull();
  });

  it('keeps handle geometry screen-sized independent of zoom', () => {
    const transform = {
      scale: 0.5,
      rotation_deg: 0,
      translation_x: 10,
      translation_y: 20,
    };
    const lowZoom = cameraOverlayScreenHandleGeometry(100, 50, transform, {
      offset: { x: 0, y: 0 },
      zoom: 50,
      canvasWidth: 400,
      canvasHeight: 300,
    });
    const highZoom = cameraOverlayScreenHandleGeometry(100, 50, transform, {
      offset: { x: 0, y: 0 },
      zoom: 200,
      canvasWidth: 400,
      canvasHeight: 300,
    });

    expect(lowZoom.rotation.y - (lowZoom.corners[0].screen.y + lowZoom.corners[1].screen.y) / 2)
      .toBeCloseTo(-20);
    expect(highZoom.rotation.y - (highZoom.corners[0].screen.y + highZoom.corners[1].screen.y) / 2)
      .toBeCloseTo(-20);
  });

  it('moves, scales, and rotates around predictable points', () => {
    const transform = {
      scale: 1,
      rotation_deg: 0,
      translation_x: 0,
      translation_y: 0,
    };
    const vp = {
      offset: { x: 0, y: 0 },
      zoom: 100,
      canvasWidth: 400,
      canvasHeight: 300,
    };

    expect(translateCameraOverlayTransform(transform, 20, 10, vp)).toEqual({
      scale: 1,
      rotation_deg: 0,
      translation_x: 10,
      translation_y: 5,
    });

    const scaled = scaleCameraOverlayTransform(
      100,
      50,
      transform,
      { x: 300, y: 150 },
      { x: 300, y: 100 },
      vp,
    );
    expect(scaled.scale).toBeCloseTo(2);
    expect(mapCameraPixelToWorkspace({ x: 50, y: 25 }, scaled)).toEqual({ x: 50, y: 25 });

    const rotated = rotateCameraOverlayTransform(
      100,
      50,
      transform,
      { x: 300, y: 150 },
      { x: 350, y: 200 },
      vp,
    );
    expect(rotated.rotation_deg).toBeCloseTo(90);
    expect(mapCameraPixelToWorkspace({ x: 50, y: 25 }, rotated).x).toBeCloseTo(50);
    expect(mapCameraPixelToWorkspace({ x: 50, y: 25 }, rotated).y).toBeCloseTo(25);
  });
});

describe('camera work area', () => {
  const warp = {
    output_width_px: 2000, output_height_px: 1500,
    homography: [1, 0, 0, 0, 1, 0, 0, 0, 1], radial_coefficient: 0,
  };
  const alignment = {
    image_width_px: 3264, image_height_px: 2448, image_warp: warp, centered_bed_mm: [110, 110],
    transform: { scale: 0.1, rotation_deg: 0, translation_x: -20, translation_y: -10 },
  };

  it('places the corrected picture on the work area the way the canvas does', () => {
    const placement = cameraWorkAreaPlacement({
      overlay: null, alignment: alignment as never, calibration: null,
      workspace: { bed_width_mm: 150, bed_height_mm: 130 },
    });
    expect(placement).toEqual({
      sourceWidthPx: 3264, sourceHeightPx: 2448, pictureWidthPx: 2000, pictureHeightPx: 1500,
      warp, bedWidthMm: 150, bedHeightMm: 130,
      // The field is centered on the drawing, as on the canvas.
      transform: { scale: 0.1, rotation_deg: 0, translation_x: 0, translation_y: 0 },
    });
    expect(cameraWorkAreaPlacement({
      overlay: null, alignment: null, calibration: null, workspace: { bed_width_mm: 150, bed_height_mm: 130 },
    })).toBeNull();
    expect(cameraWorkAreaPlacement({
      overlay: null, alignment: alignment as never, calibration: null, workspace: null,
    })).toBeNull();
  });

  it('draws only the work area, scaled to the picture it fills', () => {
    const calls: Array<[string, ...unknown[]]> = [];
    const context = new Proxy({} as Record<string, unknown>, {
      get: (_target, key: string) => (...args: unknown[]) => { calls.push([key, ...args]); },
    }) as unknown as CanvasRenderingContext2D;
    const placement = {
      sourceWidthPx: 400, sourceHeightPx: 300, pictureWidthPx: 400, pictureHeightPx: 300, warp: null,
      bedWidthMm: 100, bedHeightMm: 50,
      transform: { scale: 0.5, rotation_deg: 90, translation_x: 30, translation_y: -5 },
    };
    const image = {} as CanvasImageSource;
    drawCameraWorkArea(context, image, placement, 4);
    expect(calls).toEqual([
      ['save'], ['beginPath'], ['rect', 0, 0, 400, 200], ['clip'],
      ['scale', 4, 4], ['translate', 30, -5], ['rotate', Math.PI / 2], ['scale', 0.5, 0.5],
      ['drawImage', image, 0, 0, 400, 300],
      ['restore'],
    ]);
  });

  it('checks whether a captured frame matches saved alignment or calibration dimensions', () => {
    const frame1280 = { width_px: 1280, height_px: 720 };
    const baseAlignment = {
      transform: { scale: 0.1, rotation_deg: 0, translation_x: 0, translation_y: 0 },
      rmse_mm: 0.1,
      quality_score: 0.99,
      solved_at: '2026-12-19T10:00:00Z',
    };
    const cal1280 = {
      image_width_px: 1280,
      image_height_px: 720,
      transform: baseAlignment.transform,
      rmse_px: 0.2,
      quality_score: 0.98,
      solved_at: '2026-12-19T10:00:00Z',
    };

    expect(frameMatchesSavedMapping(null, baseAlignment, cal1280)).toBe(false);
    expect(frameMatchesSavedMapping(frame1280, null, null)).toBe(false);
    // Legacy unsized alignment applies to any frame
    expect(frameMatchesSavedMapping(frame1280, baseAlignment, null)).toBe(true);
    // Alignment dimensions take precedence over calibration
    expect(
      frameMatchesSavedMapping(frame1280, { ...baseAlignment, image_width_px: 1280, image_height_px: 720 }, null),
    ).toBe(true);
    expect(
      frameMatchesSavedMapping(frame1280, { ...baseAlignment, image_width_px: 3264, image_height_px: 2448 }, cal1280),
    ).toBe(false);
    // Falls back to calibration when alignment is absent
    expect(frameMatchesSavedMapping(frame1280, null, cal1280)).toBe(true);
    expect(
      frameMatchesSavedMapping(frame1280, null, { ...cal1280, image_width_px: 640, image_height_px: 480 }),
    ).toBe(false);
  });
});
