import { resetTransformedPath2DProbeForTests, supportsTransformedPath2DFastPath } from '../canvas/drawObjects';

/**
 * jsdom has no DOMMatrix or Path2D, so drawing code always takes its slow path there.
 * Pretend the browser passes the transformed Path2D probe. Returns the undo.
 */
export function stubTransformedPath2DSupport(): () => void {
  const originalDOMMatrix = globalThis.DOMMatrix;
  const originalPath2D = globalThis.Path2D;
  const originalCreateElement = document.createElement;
  class IdentityMatrix {
    translateSelf() { return this; }
    rotateSelf() { return this; }
    scaleSelf() { return this; }
    multiplySelf() { return this; }
  }
  const probeCtx = {
    clearRect() {},
    stroke() {},
    // The probe wants ink where the moved path is and none at the origin.
    getImageData: (x: number) => ({ data: new Uint8ClampedArray([0, 0, 0, x > 0 ? 255 : 0]) }),
  };
  globalThis.DOMMatrix = IdentityMatrix as unknown as typeof DOMMatrix;
  document.createElement = (() => ({ getContext: () => probeCtx })) as unknown as typeof document.createElement;
  globalThis.Path2D ??= class { addPath() {} } as unknown as typeof Path2D;
  resetTransformedPath2DProbeForTests();
  try {
    if (!supportsTransformedPath2DFastPath()) throw new Error('The transformed Path2D probe did not pass');
  } finally {
    document.createElement = originalCreateElement;
  }
  return () => {
    globalThis.DOMMatrix = originalDOMMatrix;
    globalThis.Path2D = originalPath2D;
    resetTransformedPath2DProbeForTests();
  };
}
