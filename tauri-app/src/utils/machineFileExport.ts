import type { OfflineMachineFileFormat } from '../services/previewService';
import type { ControllerModel, MachineProfile } from '../types/machine';
import { machineCapabilities } from './machineCapabilities';

export type MachineFileExportKind =
  | 'gcode'
  | 'ruida_rd'
  | 'trocen_ud5'
  | 'topwisdom_out'
  | 'hpgl_plt';

export interface MachineFileExportTarget {
  kind: MachineFileExportKind;
  offlineFormat?: OfflineMachineFileFormat;
  experimental: boolean;
  /** Locale key for the LaserPanel button label. */
  buttonLabelKey: string;
  /** Locale key for the File / Laser Tools menu label. */
  menuLabelKey: string;
  /** Locale key for the export success notification. */
  notificationKey: string;
}

const TARGETS: Record<MachineFileExportKind, MachineFileExportTarget> = {
  gcode: {
    kind: 'gcode',
    experimental: false,
    buttonLabelKey: 'panels.machine.laser.save_gcode',
    menuLabelKey: 'menus.laser_tools.save_machine_files',
    notificationKey: 'panels.machine.laser.notifications.gcode_exported',
  },
  ruida_rd: {
    kind: 'ruida_rd',
    experimental: false,
    buttonLabelKey: 'panels.machine.laser.save_rd',
    menuLabelKey: 'menus.laser_tools.save_ruida_rd',
    notificationKey: 'panels.machine.laser.notifications.rd_exported',
  },
  trocen_ud5: {
    kind: 'trocen_ud5',
    offlineFormat: 'trocen_ud5',
    experimental: false,
    buttonLabelKey: 'panels.machine.laser.save_trocen_ud5',
    menuLabelKey: 'menus.laser_tools.save_trocen_ud5',
    notificationKey: 'panels.machine.laser.notifications.offline_exported',
  },
  topwisdom_out: {
    kind: 'topwisdom_out',
    offlineFormat: 'topwisdom_out',
    experimental: false,
    buttonLabelKey: 'panels.machine.laser.save_topwisdom_out',
    menuLabelKey: 'menus.laser_tools.save_topwisdom_out',
    notificationKey: 'panels.machine.laser.notifications.offline_exported',
  },
  hpgl_plt: {
    kind: 'hpgl_plt',
    offlineFormat: 'hpgl_plt',
    experimental: true,
    buttonLabelKey: 'panels.machine.laser.save_hpgl_plt',
    menuLabelKey: 'menus.laser_tools.save_hpgl_plt',
    notificationKey: 'panels.machine.laser.notifications.offline_exported',
  },
};

/**
 * Determine the machine-file export format matching the active profile or
 * connected controller. Returns `null` for galvo profiles (which do not use
 * G-code or offline DSP/plotter files).
 */
export function machineFileExportTarget(
  profile?: MachineProfile | null,
  model?: ControllerModel | null,
): MachineFileExportTarget | null {
  const { driver, galvo } = machineCapabilities(profile, model);
  if (galvo) return null;
  const firmware = profile?.firmware_type?.trim().toLowerCase() ?? '';
  if (driver === 'ruida' || firmware === 'ruida') {
    return TARGETS.ruida_rd;
  }
  if (driver === 'trocen' || firmware === 'trocen' || firmware.includes('trocen') || firmware.includes('awc')) {
    return TARGETS.trocen_ud5;
  }
  if (driver === 'topwisdom' || firmware === 'topwisdom' || firmware.includes('topwisdom')) {
    return TARGETS.topwisdom_out;
  }
  if (driver === 'hpgl' || firmware === 'hpgl' || firmware === 'hpgl_plt' || firmware.includes('hpgl')) {
    return TARGETS.hpgl_plt;
  }
  return TARGETS.gcode;
}
