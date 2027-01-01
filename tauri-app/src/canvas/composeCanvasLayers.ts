export interface CanvasScreenshotSource {
  paintedCameraFrameId?: string | null;
  baseCanvas: HTMLCanvasElement;
  overlayCanvas: HTMLCanvasElement;
}

export function composeCanvasLayers(
  source: CanvasScreenshotSource,
  options: { flattenWhite?: boolean } = {},
): HTMLCanvasElement {
  const { baseCanvas, overlayCanvas } = source;
  const width = baseCanvas.width;
  const height = baseCanvas.height;
  const canvas = document.createElement('canvas');
  canvas.width = width;
  canvas.height = height;

  const ctx = canvas.getContext('2d');
  if (!ctx) {
    throw new Error('Unable to create bitmap export canvas');
  }

  if (options.flattenWhite) {
    ctx.save();
    ctx.fillStyle = '#ffffff';
    ctx.fillRect(0, 0, width, height);
    ctx.restore();
  }

  ctx.drawImage(baseCanvas, 0, 0, width, height);
  ctx.drawImage(overlayCanvas, 0, 0, width, height);
  return canvas;
}
