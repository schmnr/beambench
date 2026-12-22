import { describe, expect, it } from 'vitest';
import { makeMachineProfile } from '../../test-utils/projectFixtures';
import { machineFileExportTarget } from '../machineFileExport';

describe('machineFileExportTarget', () => {
  it('selects G-code for GRBL and generic gantry profiles', () => {
    expect(machineFileExportTarget(makeMachineProfile({ firmware_type: 'GRBL' }))?.kind).toBe('gcode');
    expect(machineFileExportTarget(null)?.kind).toBe('gcode');
  });

  it('selects Ruida .rd for Ruida profiles and connected Ruida controllers', () => {
    const fromFirmware = machineFileExportTarget(makeMachineProfile({ firmware_type: 'ruida' }));
    expect(fromFirmware).toMatchObject({
      kind: 'ruida_rd',
      experimental: false,
      buttonLabelKey: 'panels.machine.laser.save_rd',
    });

    const fromRuntime = machineFileExportTarget(makeMachineProfile({ firmware_type: 'GRBL' }), 'ruida');
    expect(fromRuntime?.kind).toBe('ruida_rd');
  });

  it('selects Beta offline exporters for Trocen and TopWisdom, and Experimental for HPGL', () => {
    expect(machineFileExportTarget(makeMachineProfile({ firmware_type: 'trocen' }))).toMatchObject({
      kind: 'trocen_ud5',
      offlineFormat: 'trocen_ud5',
      experimental: false,
    });
    expect(machineFileExportTarget(makeMachineProfile({ firmware_type: 'topwisdom' }))).toMatchObject({
      kind: 'topwisdom_out',
      offlineFormat: 'topwisdom_out',
      experimental: false,
    });
    expect(machineFileExportTarget(makeMachineProfile({ firmware_type: 'hpgl' }))).toMatchObject({
      kind: 'hpgl_plt',
      offlineFormat: 'hpgl_plt',
      experimental: true,
    });
  });

  it('returns null for galvo profiles', () => {
    expect(
      machineFileExportTarget(
        makeMachineProfile({ firmware_type: 'bsl', galvo: { field_width_mm: 110, field_height_mm: 110 } as never }),
      ),
    ).toBeNull();
  });
});
