import type { AppSettings } from '../types/commands';

export type DisplayUnit = AppSettings['display_unit']; // 'mm' | 'inches'

export const MM_PER_INCH = 25.4;

export const GRID_PRESETS_INCHES = [0.05, 0.1, 0.25, 0.5, 1] as const;

/**
 * The grid spacing in use. A metric spacing such as the 10 mm default makes an
 * odd inch grid (0.3937 in), so in inches it becomes the nearest common size
 * until an inch size is chosen.
 */
export function gridSpacingForUnit(spacingMm: number, unit: DisplayUnit): number {
  if (unit !== 'inches') return spacingMm;
  const tenThousandths = (spacingMm / MM_PER_INCH) * 10_000;
  if (Math.abs(tenThousandths - Math.round(tenThousandths)) < 1e-4) return spacingMm;
  const distance = (inches: number) => Math.abs(Math.log((inches * MM_PER_INCH) / spacingMm));
  const nearest = GRID_PRESETS_INCHES.reduce((best, next) => (distance(next) < distance(best) ? next : best));
  return nearest * MM_PER_INCH;
}

/** Convert an internal millimeter value to the user's display unit. */
export function mmToDisplay(mm: number, unit: DisplayUnit = 'mm'): number {
  return unit === 'inches' ? mm / MM_PER_INCH : mm;
}

/** Convert a value the user typed (in their display unit) back to millimeters. */
export function displayToMm(value: number, unit: DisplayUnit = 'mm'): number {
  return unit === 'inches' ? value * MM_PER_INCH : value;
}

/**
 * Round a display value to a sensible precision.
 * mm: 2 decimals, inches: 4 decimals (matches the existing
 * PropertiesToolbar / ModifiersToolbar behavior).
 */
export function roundDisplayLength(value: number, unit: DisplayUnit = 'mm'): number {
  if (!Number.isFinite(value)) return 0;
  const dp = unit === 'inches' ? 4 : 2;
  const f = 10 ** dp;
  return Math.round(value * f) / f;
}

export const GALVO_MIN_INTERVAL_MM = 0.001;

/** Scan intervals are finer than ordinary dimensions. */
export function displayLineInterval(mm: number, unit: DisplayUnit): number {
  const decimals = (unit === 'inches' ? 5 : 3) + (mm < 0.01 ? 1 : 0);
  return Number(mmToDisplay(mm, unit).toFixed(decimals));
}

// The displayed inch endpoints can fall just outside the exact mm bounds.
export function lineIntervalToMm(value: number, unit: DisplayUnit, min = 0.01, max = 10): number {
  if (value <= displayLineInterval(min, unit)) return min;
  if (value >= displayLineInterval(max, unit)) return max;
  return displayToMm(value, unit);
}

/** Short unit label for a length field. */
export function lengthUnitLabel(unit: DisplayUnit = 'mm'): string {
  return unit === 'inches' ? 'in' : 'mm';
}

/** Append a unit suffix to a translated, unit-free label. */
export function labelWithUnit(label: string, unit: string): string {
  return `${label} (${unit})`;
}

/**
 * Friendly increment for a numeric stepper. Metric returns mmStep verbatim;
 * imperial returns inchStep (default 0.05", a comfortable inch increment).
 */
export function lengthStep(unit: DisplayUnit = 'mm', mmStep = 1, inchStep = 0.05): number {
  return unit === 'inches' ? inchStep : mmStep;
}
