import { invoke } from './invoke';

export interface VirtualTarget {
  id: string;
  name: string;
  driver: string;
  model?: string | null;
  /** Also identifies a preset represented by the same controller target. */
  preset_id?: string;
  preset_name?: string;
  kind: 'controller' | 'preset' | 'profile' | 'export';
  width: number;
  height: number;
  origin: 'top_left' | 'top_right' | 'bottom_left';
  rotary: boolean;
  z: boolean;
  galvo: boolean;
  status_only?: boolean;
}

export interface VirtualCatalog {
  targets: VirtualTarget[];
  fixtures: { id: string; name: string }[];
  has_project: boolean;
}

export interface Motion {
  x: number;
  y: number;
  z: number;
  a: number;
  power: number;
  ms: number;
  command: string;
}

export interface VirtualTrace {
  /** Effective workspace for this compilation, e.g. a rotary circumference. */
  width?: number;
  height?: number;
  motions: Motion[];
  warnings: string[];
  fidelity: string;
}

export type UnsupportedReason =
  | 'hardware_limit' | 'driver_unsupported' | 'simulator_gap' | 'unverified' | 'mode_restriction';

export interface MatrixRow {
  target_id: string;
  fixture_id: string;
  status: 'passed' | 'failed' | 'unsupported' | 'untested';
  scope: 'standard' | 'synthetic_accessory';
  limitation_check?: 'rejected' | 'no_rotary_support' | 'unpowered_dwell' | 'binary_only' | 'simulated_lift_only';
  reason?: UnsupportedReason;
  detail: string;
  motions: number;
  ms: number;
  fidelity: string;
}

// This bridge deliberately has no dependency on machineService or the job store.
export const virtualMachineService = {
  catalog: () => invoke<VirtualCatalog>('virtual_machine_catalog'),
  trace: (targetId: string, fixtureId: string) =>
    invoke<VirtualTrace>('virtual_machine_trace', { targetId, fixtureId }),
  matrix: (targetIds: string[]) => invoke<MatrixRow[]>('virtual_machine_matrix', { targetIds }),
  saveReport: (report: unknown) =>
    invoke<boolean>('save_virtual_machine_report', { contents: JSON.stringify(report, null, 2) }),
};
