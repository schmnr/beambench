import type { JobProgress } from '../types/machine';
import { invoke } from './invoke';

export type FieldCalPaper = 'a4' | 'letter' | 'a3' | 'tabloid';

export interface FieldCalSheet {
  paperW: number;
  paperH: number;
  ring: number;
  perSide: number;
  ox: number;
  oy: number;
  boxHalf: number;
}

export interface FieldCalLayout {
  n: number;
  hx: number;
  hy: number;
  cx: number;
  cy: number;
}

export interface FieldCalBurnPath {
  points: [number, number][];
  closed: boolean;
}

export interface FieldCalSheetPlan {
  paper: FieldCalPaper;
  sheet: FieldCalSheet;
  layout: FieldCalLayout;
  shortOfField: boolean;
  expectedTopMm: number;
  expectedLeftMm: number;
  expectedDiagonalMm: number;
  burnPaths: FieldCalBurnPath[];
  outline: [number, number][];
}

export interface FieldCalPhotoDot {
  i: number;
  j: number;
  x: number;
  y: number;
  sx: number;
  sy: number;
}

export interface FieldCalPhotoRead {
  width: number;
  height: number;
  sheet: boolean;
  printed: [number, number][];
  cameraRmsMm: number;
  corners: [[number, number], [number, number], [number, number], [number, number]];
  dots: FieldCalPhotoDot[];
  missing: [number, number][];
  scan: boolean;
}

export interface FieldCalPhotoAnalysis {
  read: FieldCalPhotoRead;
  detectedPaper: FieldCalPaper | null;
  detectedDpi: number | null;
  previewJpegBase64: string;
  previewWidth: number;
  previewHeight: number;
}

export interface FieldCalRulerLengths {
  top: number;
  right: number;
  bottom: number;
  left: number;
  down: number;
  up: number;
}

export interface FieldCorrection {
  on: boolean;
  hx: number;
  hy: number;
  px: number[];
  py: number[];
  n: number;
  gx: number[];
  gy: number[];
  date: string;
  beforeMaxMm: number;
  beforeRmsMm: number;
  afterMaxMm: number;
  afterRmsMm: number;
  scaleXPct: number;
  scaleYPct: number;
  dots: number;
  basis: string;
}

export interface FieldCalPoint {
  i: number;
  j: number;
  asked: [number, number];
  landed: [number, number];
}

export interface FieldCalSolveResult {
  correction: FieldCorrection;
  points: FieldCalPoint[];
}

export interface BslScannerSettingsInput {
  galvo_size_mm: number;
  swap_xy: boolean;
  reverse_x: boolean;
  reverse_y: boolean;
  rotation_deg: number;
  offset_x_mm: number;
  offset_y_mm: number;
}

export const galvoFieldCalService = {
  planSheet: (
    paper: FieldCalPaper,
    fieldWidthMm: number,
    fieldHeightMm: number,
    hatchMm?: number,
  ) =>
    invoke<FieldCalSheetPlan>('galvo_field_cal_plan_sheet', {
      paper,
      fieldWidthMm,
      fieldHeightMm,
      hatchMm: hatchMm ?? null,
    }),

  saveSheetPdf: (paper: FieldCalPaper, path: string) =>
    invoke<string>('galvo_field_cal_save_sheet_pdf', { paper, path }),

  saveSheetPng: (paper: FieldCalPaper, path: string) =>
    invoke<string>('galvo_field_cal_save_sheet_png', { paper, path }),

  saveBurnSvg: (
    paper: FieldCalPaper,
    fieldWidthMm: number,
    fieldHeightMm: number,
    path: string,
    hatchMm?: number,
  ) =>
    invoke<string>('galvo_field_cal_save_burn_svg', {
      paper,
      fieldWidthMm,
      fieldHeightMm,
      hatchMm: hatchMm ?? null,
      path,
    }),

  analyzePhoto: (
    path: string,
    paper: FieldCalPaper,
    fieldWidthMm: number,
    fieldHeightMm: number,
    scanDpi?: number,
  ) =>
    invoke<FieldCalPhotoAnalysis>('galvo_field_cal_analyze_photo', {
      path,
      paper,
      fieldWidthMm,
      fieldHeightMm,
      scanDpi: scanDpi ?? null,
    }),

  solveFromPhoto: (
    layout: FieldCalLayout,
    read: FieldCalPhotoRead,
    topMm: number,
    leftMm?: number,
  ) =>
    invoke<FieldCalSolveResult>('galvo_field_cal_solve_photo', {
      request: {
        layout,
        read,
        topMm,
        leftMm: leftMm ?? null,
      },
    }),

  solveFromRuler: (layout: FieldCalLayout, lengths: FieldCalRulerLengths) =>
    invoke<FieldCalSolveResult>('galvo_field_cal_solve_ruler', {
      request: { layout, lengths },
    }),

  exportJczCor: (
    correction: FieldCorrection,
    fieldMm: number,
    orientation: { swapXy: boolean; flipX: boolean; flipY: boolean },
    path: string,
  ) =>
    invoke<string>('galvo_field_cal_export_jcz_cor', {
      request: {
        correction,
        fieldMm,
        swapXy: orientation.swapXy,
        flipX: orientation.flipX,
        flipY: orientation.flipY,
      },
      path,
    }),

  exportBslLensMap: (
    correction: FieldCorrection,
    scanner: BslScannerSettingsInput,
    fieldMm: number,
    path: string,
  ) =>
    invoke<string>('galvo_field_cal_export_bsl_lens_map', {
      request: {
        correction,
        scanner,
        fieldMm,
      },
      path,
    }),

  burnFieldCalPattern: (params: {
    sizeMm: number;
    speedMmS: number;
    powerPct: number;
    frequencyKhz?: number | null;
    pulseWidthNs?: number | null;
    sourceId?: string | null;
  }) =>
    invoke<JobProgress>('galvo_burn_field_cal_pattern', {
      sizeMm: params.sizeMm,
      speedMmS: params.speedMmS,
      powerPct: params.powerPct,
      frequencyKhz: params.frequencyKhz ?? null,
      pulseWidthNs: params.pulseWidthNs ?? null,
      sourceId: params.sourceId ?? null,
    }),

  frameFieldCalPattern: (sizeMm: number) =>
    invoke<JobProgress | null>('galvo_frame_field_cal_pattern', {
      sizeMm,
    }),
};
