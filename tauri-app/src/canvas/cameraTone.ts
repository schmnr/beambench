/**
 * How the camera picture is brightened on screen. It changes what is drawn
 * only: line-up, autofocus and pattern checks read the untouched picture.
 */
export interface CameraTone {
  /** Whole picture darker or brighter, -1 to 1. 0 leaves it alone. */
  exposure: number;
  /** Dark parts lifted, 0 to 1. 0 leaves them alone. */
  shadows: number;
}

export const NEUTRAL_CAMERA_TONE: CameraTone = { exposure: 0, shadows: 0 };

const STORAGE_KEY = 'bb-camera-tone';
/** Stops of exposure at either end of the slider. */
const EXPOSURE_STOPS = 2;
/** How hard a full Shadows slider lifts the dark parts. */
const SHADOW_STRENGTH = 2.5;

function clamp(value: number, min: number, max: number): number {
  return Number.isFinite(value) ? Math.max(min, Math.min(max, value)) : 0;
}

export function clampCameraTone(tone: Partial<CameraTone>): CameraTone {
  return {
    exposure: clamp(tone.exposure ?? 0, -1, 1),
    shadows: clamp(tone.shadows ?? 0, 0, 1),
  };
}

export function isNeutralCameraTone(tone: CameraTone): boolean {
  return tone.exposure === 0 && tone.shadows === 0;
}

/**
 * One colour value, 0 to 1, after the tone. Shadows bends the dark end up and
 * leaves white where it is, so light material does not wash out. Exposure
 * then scales everything.
 */
export function cameraToneValue(value: number, tone: CameraTone): number {
  const lifted = Math.pow(clamp(value, 0, 1), 1 / (1 + SHADOW_STRENGTH * tone.shadows));
  return clamp(lifted * Math.pow(2, EXPOSURE_STOPS * tone.exposure), 0, 1);
}

/** The tone as evenly spaced points from black to white. */
export function cameraToneTable(tone: CameraTone, steps = 64): number[] {
  return Array.from({ length: steps + 1 }, (_, index) => cameraToneValue(index / steps, tone));
}

/**
 * Apply the tone to what is already drawn. False when the pixels cannot be
 * read, and the picture is then left as it was.
 */
export function applyCameraTone(
  context: CanvasRenderingContext2D,
  width: number,
  height: number,
  tone: CameraTone,
): boolean {
  if (isNeutralCameraTone(tone) || width <= 0 || height <= 0) return true;
  try {
    const pixels = context.getImageData(0, 0, width, height);
    const lookup = new Uint8ClampedArray(256);
    for (let value = 0; value < 256; value += 1) {
      lookup[value] = Math.round(cameraToneValue(value / 255, tone) * 255);
    }
    const data = pixels.data;
    for (let index = 0; index < data.length; index += 4) {
      data[index] = lookup[data[index]];
      data[index + 1] = lookup[data[index + 1]];
      data[index + 2] = lookup[data[index + 2]];
    }
    context.putImageData(pixels, 0, 0);
    return true;
  } catch {
    return false;
  }
}

export function loadCameraTone(): CameraTone {
  try {
    const saved = JSON.parse(window.localStorage.getItem(STORAGE_KEY) ?? 'null') as Partial<CameraTone> | null;
    return saved && typeof saved === 'object' ? clampCameraTone(saved) : NEUTRAL_CAMERA_TONE;
  } catch {
    return NEUTRAL_CAMERA_TONE;
  }
}

export function saveCameraTone(tone: CameraTone): void {
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(tone));
    window.dispatchEvent(new Event('beambench:editor-choices'));
  } catch {
    // Storage can be switched off. The tone then lasts until the app closes.
  }
}
