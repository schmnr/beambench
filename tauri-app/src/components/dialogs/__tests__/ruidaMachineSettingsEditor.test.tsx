import '@testing-library/jest-dom/vitest';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { DeviceSettingsDialog } from '../DeviceSettingsDialog';
import { RuidaMachineSettingsEditor } from '../RuidaMachineSettingsEditor';
import {
  applyReturnPositionMode,
  buildRuidaExportDocument,
  calculateCalibratedRuidaStepLengthUm,
  extractReturnPositionMode,
  isRuidaBitSet,
  parseRuidaSettingsImport,
  RUIDA_BACKUP_STORAGE_KEY,
  toggleRuidaBit,
} from '../ruidaSettingsMetadata';
import { useMachineStore } from '../../../stores/machineStore';
import { useNotificationStore } from '../../../stores/notificationStore';
import { useAppStore } from '../../../stores/appStore';
import { useRemoteHostStore } from '../../../stores/remoteHostStore';
import type { MachineProfile, RuidaSettingValue } from '../../../types/machine';
import { makeAppSettings } from '../../../test-utils/projectFixtures';

const mockInvoke = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => mockInvoke(...args) }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));
vi.mock('@tauri-apps/plugin-dialog', () => ({
  open: vi.fn().mockResolvedValue(null),
  save: vi.fn().mockResolvedValue(null),
}));

const initialMachineState = useMachineStore.getState();
const initialNotificationState = useNotificationStore.getState();
const initialAppState = useAppStore.getState();

function makeSampleSettings(): RuidaSettingValue[] {
  return [
    {
      address: 0x0005,
      id: '0x0005',
      key: 'idle_speed_mm_s',
      group: 'user',
      value_kind: 'number',
      raw_value: 200_000,
      display_value: 200,
      scale: 1000,
      unit: 'mm/s',
      min_display: 1,
      max_display: 2000,
      raw_min: 1000,
      raw_max: 2_000_000,
      calibratable_axis: null,
      source: 'EduTechWiki 0x0005',
    },
    {
      address: 0x020a,
      id: '0x020A',
      key: 'idle_accel_mm_s2',
      group: 'user',
      value_kind: 'number',
      raw_value: 3_000_000,
      display_value: 3000,
      scale: 1000,
      unit: 'mm/s²',
      min_display: 10,
      max_display: 50_000,
      raw_min: 10_000,
      raw_max: 50_000_000,
      calibratable_axis: null,
      source: 'EduTechWiki 0x020A',
    },
    {
      address: 0x0010,
      id: '0x0010',
      key: 'return_position',
      group: 'user',
      value_kind: 'return_position',
      raw_value: 0x0003,
      display_value: 3,
      scale: 1,
      unit: null,
      min_display: 0,
      max_display: 65_535,
      raw_min: 0,
      raw_max: 65_535,
      calibratable_axis: null,
      source: 'EduTechWiki 0x0010',
    },
    {
      address: 0x0021,
      id: '0x0021',
      key: 'x_step_length_um',
      group: 'vendor',
      value_kind: 'number',
      raw_value: 10_000,
      display_value: 10,
      scale: 1000,
      unit: 'µm',
      min_display: 0.1,
      max_display: 500,
      raw_min: 100,
      raw_max: 500_000,
      calibratable_axis: 'X',
      source: 'EduTechWiki 0x0021',
    },
    {
      address: 0x0026,
      id: '0x0026',
      key: 'x_max_travel_mm',
      group: 'vendor',
      value_kind: 'number',
      raw_value: 500_000,
      display_value: 500,
      scale: 1000,
      unit: 'mm',
      min_display: 10,
      max_display: 5000,
      raw_min: 10_000,
      raw_max: 5_000_000,
      calibratable_axis: null,
      source: 'PiLight MEM_BED_X 0x0026',
    },
    {
      address: 0x0020,
      id: '0x0020',
      key: 'x_axis_control',
      group: 'vendor',
      value_kind: 'axis_control_bitmask',
      raw_value: 0x0080,
      display_value: 0x0080,
      scale: 1,
      unit: null,
      min_display: 0,
      max_display: 65_535,
      raw_min: 0,
      raw_max: 65_535,
      calibratable_axis: null,
      source: 'EduTechWiki 0x0020',
    },
    {
      address: 0x0013,
      id: '0x0013',
      key: 'laser1_max_power_pct',
      group: 'vendor',
      value_kind: 'number',
      raw_value: 100,
      display_value: 100,
      scale: 1,
      unit: '%',
      min_display: 1,
      max_display: 100,
      raw_min: 1,
      raw_max: 100,
      calibratable_axis: null,
      source: 'EduTechWiki 0x0013',
    },
  ];
}

function makeProfile(overrides: Partial<MachineProfile> = {}): MachineProfile {
  return {
    id: 'prof-ruida',
    name: 'CO2 Ruida',
    bed_width_mm: 500,
    bed_height_mm: 300,
    max_speed_mm_min: 24000,
    max_power_percent: 100,
    s_value_max: 1000,
    homing_enabled: true,
    default_baud_rate: 115200,
    firmware_type: 'ruida',
    notes: '',
    origin: 'top_right',
    laser_offset_x: 0,
    laser_offset_y: 0,
    enable_laser_offset: false,
    swap_xy: false,
    selected_camera_id: null,
    camera_calibration: null,
    camera_alignment: null,
    job_checklist: false,
    frame_continuously: false,
    laser_on_when_framing: false,
    tab_pulse_width_ms: 0,
    cnc_machine: false,
    use_constant_power: false,
    emit_s_every_g1: false,
    use_g0_for_overscan: true,
    scanning_offsets: [],
    enable_scanning_offset: false,
    dot_width_mm: 0,
    enable_dot_width: false,
    ...overrides,
  };
}

beforeEach(() => {
  mockInvoke.mockReset();
  window.localStorage.removeItem(RUIDA_BACKUP_STORAGE_KEY);
  useRemoteHostStore.setState({ enabled: false, busy: false });
  useAppStore.setState({ settings: makeAppSettings({ display_unit: 'mm', speed_time_unit: 'seconds' }) });
});

afterEach(() => {
  cleanup();
  window.localStorage.removeItem(RUIDA_BACKUP_STORAGE_KEY);
  useMachineStore.setState(initialMachineState, true);
  useNotificationStore.setState(initialNotificationState, true);
  useAppStore.setState(initialAppState, true);
});

describe('ruidaSettingsMetadata helpers', () => {
  it('preserves unrelated bits when updating return position or axis control flags', () => {
    expect(extractReturnPositionMode(0x0003)).toBe('origin');
    expect(applyReturnPositionMode(0x0003, 'absolute_origin')).toBe(0x8003);
    expect(applyReturnPositionMode(0x8003, 'no_return')).toBe(0x4003);

    expect(isRuidaBitSet(0x0080, 7)).toBe(true);
    expect(toggleRuidaBit(0x0080, 0, true)).toBe(0x0081);
    expect(toggleRuidaBit(0x0081, 7, false)).toBe(0x0001);
  });

  it('calibrates Ruida step length (µm) proportionally with measured/requested and enforces bounds', () => {
    const ok = calculateCalibratedRuidaStepLengthUm(10.0, 100, 98.5);
    expect(ok).toEqual({
      ok: true,
      newStepLengthUm: 9.85,
      newRaw: 9850,
      ratio: 0.985,
    });

    expect(calculateCalibratedRuidaStepLengthUm(10, 100, 0)).toEqual({
      ok: false,
      reason: 'invalid_distance',
    });
    expect(calculateCalibratedRuidaStepLengthUm(10, 100, 10)).toEqual({
      ok: false,
      reason: 'ratio_out_of_bounds',
    });
    expect(calculateCalibratedRuidaStepLengthUm(400, 100, 200)).toEqual({
      ok: false,
      reason: 'step_out_of_bounds',
    });
  });

  it('parses Beam Bench JSON and .lbset files strictly against the allowlist', () => {
    const sample = makeSampleSettings();
    const exported = JSON.stringify(buildRuidaExportDocument(sample, 'CO2', '2026-12-22T00:00:00Z'));
    const parsedExport = parseRuidaSettingsImport(exported, sample);
    expect(parsedExport).toEqual({
      ok: true,
      rawByAddress: {
        0x0005: 200_000,
        0x020a: 3_000_000,
        0x0010: 0x0003,
        0x0021: 10_000,
        0x0026: 500_000,
        0x0020: 0x0080,
        0x0013: 100,
      },
      skippedCount: 0,
    });

    const lbset = JSON.stringify({
      Settings: [
        { ID: '0x0005', Value: 250, Name: 'Idle speed' },
        { ID: '0x21', Value: 6.25, Name: 'X step length' },
        { ID: '0x057E', Value: 999, Name: 'Unallowlisted card ID' },
      ],
    });
    expect(parseRuidaSettingsImport(lbset, sample)).toEqual({
      ok: true,
      rawByAddress: {
        0x0005: 250_000,
        0x0021: 6_250,
      },
      skippedCount: 1,
    });

    const unallowlistedOnly = JSON.stringify({ Settings: [{ ID: '0x057E', Value: 1 }] });
    expect(parseRuidaSettingsImport(unallowlistedOnly, sample)).toEqual({
      ok: false,
      error: 'no_allowlisted_settings',
    });
  });
});

describe('RuidaMachineSettingsEditor', () => {
  function setupEditor(sessionState: 'ready' | 'running' = 'ready') {
    const profile = makeProfile();
    const sample = makeSampleSettings();
    useMachineStore.setState({
      profiles: [profile],
      activeProfileId: profile.id,
      sessionState,
      runtimeControllerModel: 'ruida',
      loadProfiles: vi.fn().mockResolvedValue(undefined),
      refreshPorts: vi.fn().mockResolvedValue(undefined),
    });
    mockInvoke.mockImplementation(async (cmd: string, args?: { writes?: { address: number; raw_value: number }[] }) => {
      if (cmd === 'read_ruida_settings') return sample.map((s) => ({ ...s }));
      if (cmd === 'write_ruida_settings') {
        const writes = args?.writes ?? [];
        const written = writes.map((w) => {
          const base = sample.find((s) => s.address === w.address)!;
          return { ...base, raw_value: w.raw_value, display_value: w.raw_value / base.scale };
        });
        return { written, total_written: written.length };
      }
      return null;
    });
  }

  it('renders User Settings expanded and Vendor Settings collapsed behind a caution banner', async () => {
    setupEditor();
    render(<RuidaMachineSettingsEditor />);

    expect(await screen.findByTestId('ruida-group-user')).toBeInTheDocument();
    expect(screen.getByTestId('ruida-input-0x0005')).toHaveValue(200);
    expect(screen.getByTestId('ruida-vendor-caution-banner')).toBeInTheDocument();
    expect(screen.queryByTestId('ruida-input-0x0021')).not.toBeInTheDocument();

    fireEvent.click(screen.getByTestId('ruida-group-toggle-vendor'));
    expect(screen.getByTestId('ruida-input-0x0021')).toHaveValue(10);
  });

  it('stages edits, supports Calibrate Axis, saves pre-write JSON backup, and writes on confirmation', async () => {
    setupEditor();
    render(<RuidaMachineSettingsEditor />);

    await screen.findByTestId('ruida-input-0x0005');
    fireEvent.change(screen.getByTestId('ruida-input-0x0005'), { target: { value: '275' } });
    expect(screen.getByTestId('ruida-staged-diff')).toBeInTheDocument();

    // Expand Vendor Settings and calibrate X step length (10 µm * 98 / 100 = 9.8 µm).
    fireEvent.click(screen.getByTestId('ruida-group-toggle-vendor'));
    fireEvent.click(screen.getByTestId('ruida-calibrate-btn-0x0021'));
    fireEvent.change(screen.getByTestId('ruida-calibrate-measured-0x0021'), { target: { value: '98' } });
    expect(screen.getByTestId('ruida-calibrate-preview-0x0021')).toHaveTextContent('9.8');
    fireEvent.click(screen.getByTestId('ruida-calibrate-stage-0x0021'));
    expect(screen.getByTestId('ruida-input-0x0021')).toHaveValue(9.8);

    fireEvent.click(screen.getByTestId('ruida-write-btn'));
    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith('write_ruida_settings', {
        writes: [
          { address: 0x0005, raw_value: 275_000 },
          { address: 0x0021, raw_value: 9_800 },
        ],
      });
    });

    // Verify automatic rolling pre-write backup was saved to localStorage.
    const stored = JSON.parse(window.localStorage.getItem(RUIDA_BACKUP_STORAGE_KEY) ?? '[]');
    expect(stored.length).toBe(1);
    expect(stored[0].profile_name).toBe('CO2 Ruida');
  });

  it('rereads the controller after a partial EEPROM write and retains the error', async () => {
    setupEditor();
    render(<RuidaMachineSettingsEditor />);
    const input = await screen.findByTestId('ruida-input-0x0005');
    fireEvent.change(input, { target: { value: '275' } });
    const sample = makeSampleSettings();
    const after = sample.map((s) => s.address === 5 ? { ...s, raw_value: 255000, display_value: 255 } : s);
    mockInvoke.mockRejectedValueOnce(new Error('partial write')).mockResolvedValueOnce(after);
    fireEvent.click(screen.getByTestId('ruida-write-btn'));
    expect(await screen.findByTestId('ruida-save-error')).toHaveTextContent('partial write');
    expect(screen.getByTestId('ruida-input-0x0005')).toHaveValue(255);
    expect(screen.queryByTestId('ruida-staged-diff')).toBeNull();
  });

  it('blocks EEPROM writes when controller is running', async () => {
    setupEditor('running');
    render(<RuidaMachineSettingsEditor />);

    await screen.findByTestId('ruida-input-0x0005');
    fireEvent.change(screen.getByTestId('ruida-input-0x0005'), { target: { value: '240' } });
    expect(screen.getByTestId('ruida-write-blocked')).toBeInTheDocument();
    expect(screen.getByTestId('ruida-write-btn')).toBeDisabled();
  });

  it('mounts Ruida Settings tab in DeviceSettingsDialog only on Ruida profiles', async () => {
    setupEditor();
    render(<DeviceSettingsDialog onClose={() => {}} />);

    expect(await screen.findByRole('tab', { name: 'Ruida Settings' })).toBeInTheDocument();
    expect(screen.queryByRole('tab', { name: 'GRBL Settings' })).not.toBeInTheDocument();

    cleanup();

    const grblProfile = makeProfile({ id: 'prof-grbl', name: 'GRBL', firmware_type: 'grbl' });
    useMachineStore.setState({
      profiles: [grblProfile],
      activeProfileId: grblProfile.id,
      runtimeControllerModel: 'grbl',
      loadProfiles: vi.fn().mockResolvedValue(undefined),
      refreshPorts: vi.fn().mockResolvedValue(undefined),
    });
    render(<DeviceSettingsDialog onClose={() => {}} />);

    expect(await screen.findByRole('tab', { name: 'GRBL Settings' })).toBeInTheDocument();
    expect(screen.queryByRole('tab', { name: 'Ruida Settings' })).not.toBeInTheDocument();
  });
});
