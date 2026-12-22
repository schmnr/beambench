/** Position and size of a window inside the app, in screen pixels. */
export interface WindowFrame {
  left: number;
  top: number;
  width: number;
  height: number;
}

export type ResizeEdge = 'n' | 's' | 'e' | 'w' | 'nw' | 'ne' | 'sw' | 'se';

interface Size {
  width: number;
  height: number;
}

function clamp(value: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, value));
}

/**
 * The frame after dragging one edge or corner. The opposite side stays put,
 * the window keeps its smallest size, no side is dragged out of the app window,
 * and enough of the title bar stays in it to grab.
 */
export function resizeFrame(
  start: WindowFrame,
  edge: ResizeEdge,
  dx: number,
  dy: number,
  min: Size,
): WindowFrame {
  const next = { ...start };
  if (edge.includes('e')) {
    next.width = clamp(start.width + dx, min.width, Math.max(min.width, window.innerWidth - start.left));
  } else if (edge.includes('w')) {
    const right = start.left + start.width;
    const furthestLeft = Math.max(start.left, window.innerWidth - 100);
    const smallest = Math.max(min.width, right - furthestLeft);
    next.width = clamp(start.width - dx, smallest, Math.max(smallest, right));
    next.left = right - next.width;
  }
  if (edge.includes('s')) {
    next.height = clamp(start.height + dy, min.height, Math.max(min.height, window.innerHeight - start.top));
  } else if (edge.includes('n')) {
    const bottom = start.top + start.height;
    const furthestTop = Math.max(start.top, window.innerHeight - 40);
    const smallest = Math.max(min.height, bottom - furthestTop);
    next.height = clamp(start.height - dy, smallest, Math.max(smallest, bottom));
    next.top = bottom - next.height;
  }
  return next;
}

/** Shrink and shift a frame so all of it shows, as far as its smallest size allows. */
export function fitFrameToApp(frame: WindowFrame, min: Size): WindowFrame {
  const width = clamp(frame.width, min.width, Math.max(min.width, window.innerWidth));
  const height = clamp(frame.height, min.height, Math.max(min.height, window.innerHeight));
  return {
    left: clamp(frame.left, 0, Math.max(0, window.innerWidth - width)),
    top: clamp(frame.top, 0, Math.max(0, window.innerHeight - height)),
    width,
    height,
  };
}

/** A remembered window. No size means the user only moved it. */
export type SavedWindowFrame = Pick<WindowFrame, 'left' | 'top'> & Partial<Size>;

const STORAGE_KEY = 'beambench.windowFrames';

function readAll(): Record<string, unknown> {
  try {
    const saved: unknown = JSON.parse(window.localStorage.getItem(STORAGE_KEY) ?? '{}');
    return saved !== null && typeof saved === 'object' && !Array.isArray(saved)
      ? saved as Record<string, unknown>
      : {};
  } catch {
    return {};
  }
}

export function loadWindowFrame(id: string): SavedWindowFrame | null {
  const saved = readAll()[id] as Partial<WindowFrame> | null | undefined;
  if (!Number.isFinite(saved?.left) || !Number.isFinite(saved?.top)) return null;
  const { left, top, width, height } = saved as WindowFrame;
  return Number.isFinite(width) && width > 0 && Number.isFinite(height) && height > 0
    ? { left, top, width, height }
    : { left, top };
}

export function saveWindowFrame(id: string, frame: SavedWindowFrame): void {
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify({ ...readAll(), [id]: frame }));
  } catch {
    // Without storage the window simply opens centered next time.
  }
}

export function forgetWindowFrames(): void {
  try {
    window.localStorage.removeItem(STORAGE_KEY);
  } catch {
    // Nothing was saved.
  }
}
