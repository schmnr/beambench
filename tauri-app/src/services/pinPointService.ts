import { invoke } from './invoke';

export type PinPointMode = 'rectangle' | 'polygon';
export type PinPointSource = 'live' | 'manual';

export interface PinPointCoord {
  x_mm: number;
  y_mm: number;
  source: PinPointSource;
}

export interface PinPointBoundaryBounds {
  x_mm: number;
  y_mm: number;
  width_mm: number;
  height_mm: number;
}

export interface PinPointBoundaryResult {
  object_id: string;
  layer_id: string;
  created_layer: boolean;
  mode: PinPointMode;
  point_count: number;
  locked: boolean;
  bounds: PinPointBoundaryBounds;
}

export const pinPointService = {
  capturePosition: (manualXMm?: number | null, manualYMm?: number | null) =>
    invoke<PinPointCoord>('capture_pin_point_position', {
      manualXMm: manualXMm ?? null,
      manualYMm: manualYMm ?? null,
    }),

  applyBoundary: (
    mode: PinPointMode,
    points: Array<[number, number]>,
    label?: string | null,
    lockObject = true,
  ) =>
    invoke<PinPointBoundaryResult>('apply_pin_point_boundary', {
      mode,
      points,
      label: label ?? null,
      lockObject,
    }),
};
