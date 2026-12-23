import { invoke } from './invoke';
import type { Point2D } from '../types/project';

export type PrintAndCutMode = 'align_no_scale' | 'align_with_scale';

export interface PrintAndCutAlignment {
  mode: PrintAndCutMode;
  design_target_1: Point2D;
  design_target_2: Point2D;
  machine_position_1: Point2D;
  machine_position_2: Point2D;
  rotation_deg: number;
  scale: number;
  translation_mm: Point2D;
  design_distance_mm: number;
  measured_distance_mm: number;
  residual_error_mm: number;
}

export interface PrintAndCutStateSnapshot {
  design_target_1: Point2D | null;
  design_target_2: Point2D | null;
  machine_position_1: Point2D | null;
  machine_position_2: Point2D | null;
  mode: PrintAndCutMode;
  active: boolean;
  alignment: PrintAndCutAlignment | null;
  preview_alignment: PrintAndCutAlignment | null;
  preview_error: string | null;
  preview_no_scale: PrintAndCutAlignment | null;
  preview_with_scale: PrintAndCutAlignment | null;
  preview_with_scale_error: string | null;
}

export const printAndCutService = {
  getState: () => invoke<PrintAndCutStateSnapshot>('get_print_and_cut_state'),

  setTarget: (slot: 1 | 2, xMm: number, yMm: number) =>
    invoke<PrintAndCutStateSnapshot>('set_print_and_cut_target', {
      slot,
      xMm,
      yMm,
    }),

  captureMachinePosition: (slot: 1 | 2, xMm?: number | null, yMm?: number | null) =>
    invoke<PrintAndCutStateSnapshot>('capture_print_and_cut_machine_position', {
      slot,
      xMm: xMm ?? null,
      yMm: yMm ?? null,
    }),

  activate: (mode: PrintAndCutMode) =>
    invoke<PrintAndCutStateSnapshot>('activate_print_and_cut', { mode }),

  clear: () => invoke<PrintAndCutStateSnapshot>('clear_print_and_cut'),
};
