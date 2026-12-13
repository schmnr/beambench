import type { RasterSettings } from '../types/project';

// Keep legacy crosshatch files in sync with the planner's effective angle passes.
export function fillAngles(raster: RasterSettings) {
  const raw = raster.angle_passes ?? 1;
  const count = raster.crosshatch && raw <= 1 ? 2 : raw;
  const increment = raster.angle_increment_deg ?? 90;
  const angles = Array.from({ length: Math.min(count, 36) }, (_, i) => {
    const angle = (raster.scan_angle ?? 0) + i * increment;
    return Number((((angle % 360) + 360) % 360).toFixed(3)) + '°';
  });
  if (count > angles.length) angles.push('…');
  return { count, increment, sequence: angles.join(' / '), sweeps: count * (raster.passes ?? 1) };
}
