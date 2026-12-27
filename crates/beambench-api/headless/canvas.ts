// Runs in an isolated, disposable headless browser page with no Tauri bridge.
// Draw the same two layers as Canvas.tsx and compose them before PNG encoding.
import { CanvasRenderer } from '../../../tauri-app/src/canvas/CanvasRenderer';
import { composeCanvasLayers } from '../../../tauri-app/src/canvas/composeCanvasLayers';
import { cameraBedOffset, offsetCameraTransform } from '../../../tauri-app/src/canvas/cameraOverlay';
import { zoomToFitBounds } from '../../../tauri-app/src/canvas/ViewportTransform';
import { selectCanvasTheme } from '../../../tauri-app/src/canvas/constants';
import { gridSpacingForUnit } from '../../../tauri-app/src/utils/lengthUnits';

async function paint(input) {
  const { width, height, workspace, objects, layers, view, settings, camera, images } = input;
  const makeCanvas = () => Object.assign(document.createElement('canvas'), {width, height});
  const baseCanvas = makeCanvas(), overlayCanvas = makeCanvas();
  const base = new CanvasRenderer(baseCanvas.getContext('2d'));
  const overlay = new CanvasRenderer(overlayCanvas.getContext('2d'));
  const fit = zoomToFitBounds({ min: {x:0,y:0}, max: {x: workspace.bed_width_mm, y:workspace.bed_height_mm} }, width, height);
  const vp = {
    ...(input.fit ? fit : { zoom:view.zoom, offset:{x:view.offset[0],y:view.offset[1]} }),
    canvasWidth:width, canvasHeight:height,
  };
  let cameraOverlay;
  if (camera) {
    const { frame, display, centered_bed_mm, tone, warp } = camera;
    const shift = cameraBedOffset(centered_bed_mm, workspace);
    cameraOverlay = {
      frameHandleId: frame.handle_id, sourceWidthPx: frame.width_px, sourceHeightPx: frame.height_px,
      widthPx: warp?.output_width_px ?? frame.width_px, heightPx: warp?.output_height_px ?? frame.height_px,
      imageWarp: warp, transform: offsetCameraTransform(display.effective_transform, shift.x, shift.y),
      opacity: display.overlay_opacity, tone,
    };
  }
  await base.preloadImages(images, camera && {id:camera.frame.handle_id, url:camera.url});
  for (const obj of objects) {
    const code = input.barcodes[obj.id];
    if (code) base.preloadBarcode({ ...obj, data: code.data }, code.path);
  }
  const theme = settings.theme === 'system'
    ? (matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light') : settings.theme;
  const params = {
    workspace, objects, layers, selectedObjectIds: view.selected_ids, vp, gridVisible:view.grid,
    gridSpacingMm: gridSpacingForUnit(settings.spacing, settings.unit), showOrigin: !settings.galvo,
    centeredCoordinates:settings.galvo, toolOverlay:{type:'none'}, cameraOverlay,
    theme:selectCanvasTheme(theme,settings.dark), antialiasing:settings.antialiasing,
    filledRendering:settings.mode==='filled', useLayerAppearance:settings.mode==='by_layer',
    selectionIsolationObjectId:input.isolation, displayUnit:settings.unit,
  };
  await document.fonts.ready;
  base.renderBaseScene(params);
  overlay.renderToolOverlay(params);
  return composeCanvasLayers({baseCanvas, overlayCanvas}).toDataURL('image/png');
}

async function run() {
  const encoded = document.getElementById('scene').textContent;
  document.body.replaceChildren();
  const bytes = Uint8Array.from(atob(encoded), c => c.charCodeAt(0));
  document.body.textContent = await paint(JSON.parse(new TextDecoder().decode(bytes)));
}
run().catch(e => { document.body.textContent = 'Render failed. ' + e.message; });
