// Paint the desktop scene and selection into a single private surface.
import { SurfaceCanvas } from './surface';
import { CanvasRenderer, type RenderParams } from '../../../tauri-app/src/canvas/CanvasRenderer';
import { cameraBedOffset, offsetCameraTransform } from '../../../tauri-app/src/canvas/cameraOverlay';
import { zoomToFitBounds } from '../../../tauri-app/src/canvas/ViewportTransform';
import { selectCanvasTheme } from '../../../tauri-app/src/canvas/constants';
import { effectiveTransformLocks } from '../../../tauri-app/src/utils/transformLocks';
import { cylinderLengthText } from '../../../tauri-app/src/utils/cylinderText';
import { gridSpacingForUnit } from '../../../tauri-app/src/utils/lengthUnits';

async function renderScene(json: string) {
  const input = JSON.parse(json);
  const { width, height, workspace, objects, layers, view, settings, camera, images } = input;
  const canvas = Object.assign(new SurfaceCanvas(), { width, height });
  const base = new CanvasRenderer(canvas.getContext('2d'));
  const fit = zoomToFitBounds(
    { min: { x: 0, y: 0 }, max: { x: workspace.bed_width_mm, y: workspace.bed_height_mm } },
    width,
    height,
  );
  const vp = {
    ...(input.fit ? fit : { zoom: view.zoom, offset: { x: view.offset[0], y: view.offset[1] } }),
    canvasWidth: width,
    canvasHeight: height,
  };
  let cameraOverlay;
  if (camera) {
    const { frame, display, centered_bed_mm, tone, warp } = camera;
    const shift = cameraBedOffset(centered_bed_mm, workspace);
    cameraOverlay = {
      frameHandleId: frame.handle_id,
      sourceWidthPx: frame.width_px,
      sourceHeightPx: frame.height_px,
      widthPx: warp?.output_width_px ?? frame.width_px,
      heightPx: warp?.output_height_px ?? frame.height_px,
      imageWarp: warp,
      transform: offsetCameraTransform(display.effective_transform, shift.x, shift.y),
      opacity: display.overlay_opacity,
      tone,
    };
  }
  await base.preloadImages(images, camera && { id: camera.frame.handle_id, url: camera.url });
  for (const obj of objects) {
    const code = input.barcodes[obj.id];
    if (code) base.preloadBarcode({ ...obj, data: code.data }, code.path);
  }
  const theme = settings.theme === 'system' ? (settings.dark ? 'dark' : 'light') : settings.theme;
  const params: RenderParams = {
    workspace,
    objects,
    layers,
    selectedObjectIds: view.selected_ids,
    vp,
    gridVisible: view.grid,
    gridSpacingMm: gridSpacingForUnit(settings.spacing, settings.unit),
    showOrigin: !settings.galvo,
    centeredCoordinates: settings.galvo,
    toolOverlay:
      cameraOverlay && camera.display.overlay_adjust_mode
        ? {
            type: 'camera-overlay-adjust',
            widthPx: cameraOverlay.widthPx,
            heightPx: cameraOverlay.heightPx,
            transform: cameraOverlay.transform,
          }
        : { type: 'none' },
    transformLocks:
      view.mode === 'run'
        ? { move_enabled: false, size_enabled: false, rotate_enabled: false, shear_enabled: false }
        : effectiveTransformLocks(
            objects.filter((o: { id: string }) => view.selected_ids.includes(o.id)),
          ),
    persistentTabMarkers: input.tabs,
    cylinderBand:
      input.cylinder && !settings.rotary
        ? {
            ...input.cylinder,
            label: cylinderLengthText(2 * input.cylinder.halfWidthMm, settings.unit),
          }
        : undefined,
    cameraOverlay,
    theme: selectCanvasTheme(theme, settings.dark),
    antialiasing: settings.antialiasing,
    filledRendering: settings.mode === 'filled',
    useLayerAppearance: settings.mode === 'by_layer',
    selectionIsolationObjectId: input.isolation,
    displayUnit: settings.unit,
  };
  base.renderBaseScene(params);
  base.renderToolOverlay(params, false);
  return canvas.id;
}

Object.assign(globalThis, { renderScene });
