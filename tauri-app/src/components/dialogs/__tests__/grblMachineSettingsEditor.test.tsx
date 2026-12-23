import '@testing-library/jest-dom/vitest';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { DeviceSettingsDialog } from '../DeviceSettingsDialog';
import { GrblMachineSettingsEditor } from '../GrblMachineSettingsEditor';
import {
  buildGrblExportDocument,
  calculateCalibratedStepsPerMm,
  GRBL_BACKUP_STORAGE_KEY,
  isBitmaskBitSet,
  parseGrblSettingsImport,
  toggleBitmaskBit,
} from '../grblSettingsMetadata';
import { useMachineStore } from '../../../stores/machineStore';
import { useNotificationStore } from '../../../stores/notificationStore';
import { useAppStore } from '../../../stores/appStore';
import { useRemoteHostStore } from '../../../stores/remoteHostStore';
import type { MachineProfile } from '../../../types/machine';
import { makeAppSettings } from '../../../test-utils/projectFixtures';
import { chooseOptionByValue } from '../../../test-utils/selectHelpers';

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

function makeProfile(overrides: Partial<MachineProfile> = {}): MachineProfile {
  return {
    id: 'prof-grbl',
    name: 'Diode Laser',
    bed_width_mm: 400,
    bed_height_mm: 400,
    max_speed_mm_min: 6000,
    max_power_percent: 100,
    s_value_max: 1000,
    homing_enabled: true,
    default_baud_rate: 115200,
    firmware_type: 'grbl',
    notes: '',
    origin: 'bottom_left',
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
    serial_dtr_mode: 'auto',
    grbl_jog_mode: 'auto',
    ...overrides,
  };
}

beforeEach(() => {
  mockInvoke.mockReset();
  window.localStorage.removeItem(GRBL_BACKUP_STORAGE_KEY);
  useRemoteHostStore.setState({ enabled: false, busy: false });
  useAppStore.setState({ settings: makeAppSettings({ display_unit: 'mm', speed_time_unit: 'minutes' }) });
});

afterEach(() => {
  cleanup();
  window.localStorage.removeItem(GRBL_BACKUP_STORAGE_KEY);
  useMachineStore.setState(initialMachineState, true);
  useNotificationStore.setState(initialNotificationState, true);
  useAppStore.setState(initialAppState, true);
});

describe('grblSettingsMetadata helpers', () => {
  it('toggles bitmask bits while preserving higher grblHAL bits', () => {
    expect(isBitmaskBitSet('5', 0)).toBe(true);
    expect(isBitmaskBitSet('5', 1)).toBe(false);
    expect(isBitmaskBitSet('5', 2)).toBe(true);
    // Preserve bit 3 (value 8) when toggling Y (bit 1)
    expect(toggleBitmaskBit('9', 1, true)).toBe('11');
    expect(toggleBitmaskBit('11', 0, false)).toBe('10');
  });

  it('calculates calibrated steps/mm and enforces sanity bounds', () => {
    const ok = calculateCalibratedStepsPerMm(80, 100, 98.5);
    expect(ok).toEqual({
      ok: true,
      newStepsPerMm: 81.218,
      ratio: 100 / 98.5,
    });

    expect(calculateCalibratedStepsPerMm(80, 100, 0)).toEqual({
      ok: false,
      reason: 'invalid_distance',
    });
    expect(calculateCalibratedStepsPerMm(80, 100, 10)).toEqual({
      ok: false,
      reason: 'ratio_out_of_bounds',
    });
    expect(calculateCalibratedStepsPerMm(50000, 100, 30)).toEqual({
      ok: false,
      reason: 'steps_out_of_bounds',
    });
  });

  it('parses Beam Bench JSON, flat JSON, .lbset arrays, and raw $$ dumps while rejecting DSP hex files', () => {
    const exported = JSON.stringify(
      buildGrblExportDocument({ $30: '1000', $32: '1', $100: '80' }, 'Test', '2026-12-22T00:00:00Z'),
    );
    expect(parseGrblSettingsImport(exported)).toEqual({
      ok: true,
      settings: { $30: '1000', $32: '1', $100: '80' },
      skippedCount: 0,
    });

    const lbsetGrbl = JSON.stringify({
      Settings: [
        { Desc: 'Max spindle speed', ID: '$30', Value: 255 },
        { Desc: 'Laser mode', ID: 32, Value: true },
        { Desc: 'Non-GRBL entry', ID: '0x0203', Value: 42 },
      ],
    });
    expect(parseGrblSettingsImport(lbsetGrbl)).toEqual({
      ok: true,
      settings: { $30: '255', $32: '1' },
      skippedCount: 1,
    });

    const dspOnlyLbset = JSON.stringify([{ Desc: 'Vendor reg', ID: '0x0203', Value: 123 }]);
    expect(parseGrblSettingsImport(dspOnlyLbset)).toEqual({
      ok: false,
      error: 'no_grbl_settings',
    });

    const rawDump = '; comment\n$30=1000\n$100=80.25\n';
    expect(parseGrblSettingsImport(rawDump)).toEqual({
      ok: true,
      settings: { $30: '1000', $100: '80.25' },
      skippedCount: 0,
    });
  });
});

describe('GrblMachineSettingsEditor', () => {
  const sampleSettings: Record<string, string> = {
    $0: '10',
    $2: '0',
    $3: '2',
    $10: '1',
    $22: '1',
    $23: '3',
    $30: '255',
    $32: '0',
    $100: '80',
    $110: '6000',
    $130: '400',
    $376: '1',
  };

  function setupEditor(profileOverrides: Partial<MachineProfile> = {}, sessionState: 'ready' | 'running' | 'disconnected' | 'error' = 'ready') {
    const profile = makeProfile(profileOverrides);
    const saveProfile = vi.fn().mockResolvedValue(undefined);
    useMachineStore.setState({
      profiles: [profile],
      activeProfileId: profile.id,
      sessionState,
      saveProfile,
      loadProfiles: vi.fn().mockResolvedValue(undefined),
      refreshPorts: vi.fn().mockResolvedValue(undefined),
    });
    mockInvoke.mockImplementation(async (cmd: string) => {
      if (cmd === 'get_grbl_settings') return { ...sampleSettings };
      if (cmd === 'set_grbl_setting') return null;
      return null;
    });
    return { profile, saveProfile };
  }

  it('groups GRBL 1.1 and extended $133+ settings into collapsible sections with bitmasks', async () => {
    setupEditor();
    render(<GrblMachineSettingsEditor />);

    expect(await screen.findByTestId('grbl-group-laser_spindle')).toBeInTheDocument();
    expect(screen.getByTestId('grbl-group-motion_speeds')).toBeInTheDocument();
    expect(screen.getByTestId('grbl-group-steps_per_mm')).toBeInTheDocument();
    expect(screen.getByTestId('grbl-group-homing_limits')).toBeInTheDocument();
    expect(screen.getByTestId('grbl-group-step_dir_polarity')).toBeInTheDocument();
    expect(screen.getByTestId('grbl-group-extended')).toBeInTheDocument();

    // $3 bitmask = 2 -> Y checked, X & Z unchecked
    const xCheck = screen.getByRole('checkbox', { name: '$3 X' });
    const yCheck = screen.getByRole('checkbox', { name: '$3 Y' });
    const zCheck = screen.getByRole('checkbox', { name: '$3 Z' });
    expect(xCheck).not.toBeChecked();
    expect(yCheck).toBeChecked();
    expect(zCheck).not.toBeChecked();

    // Toggling X updates bitmask to 3 without immediately writing EEPROM
    fireEvent.click(xCheck);
    expect(screen.getByTestId('grbl-bitmask-value-$3')).toHaveTextContent('3');
    expect(mockInvoke.mock.calls.filter(([cmd]) => cmd === 'set_grbl_setting')).toHaveLength(0);

    // Collapsing a group hides its rows
    fireEvent.click(screen.getByTestId('grbl-group-toggle-extended'));
    expect(screen.queryByText('$376')).toBeNull();
  });

  it('highlights $32=0 laser-mode warning and $30 mismatch with 1-click Sync', async () => {
    const { saveProfile } = setupEditor({ s_value_max: 1000 });
    render(<GrblMachineSettingsEditor />);

    expect(await screen.findByTestId('grbl-laser-mode-warning')).toBeInTheDocument();
    expect(screen.getByTestId('grbl-s-value-mismatch')).toHaveTextContent('255');
    expect(screen.getByTestId('grbl-s-value-mismatch')).toHaveTextContent('1000');

    // 1-click Sync updates profile s_value_max to 255
    fireEvent.click(screen.getByTestId('grbl-sync-s-value-btn'));
    await waitFor(() => {
      expect(saveProfile).toHaveBeenCalledWith(expect.objectContaining({ s_value_max: 255 }));
    });

    // 1-click Stage $32=1 stages change rather than writing immediately
    fireEvent.click(screen.getByTestId('grbl-stage-laser-mode-btn'));
    expect(screen.getByTestId('grbl-staged-diff')).toHaveTextContent('$32');
    expect(mockInvoke.mock.calls.filter(([cmd]) => cmd === 'set_grbl_setting')).toHaveLength(0);
  });

  it('stages edits, saves an automatic pre-write backup, writes on explicit Write, and supports Revert', async () => {
    setupEditor();
    render(<GrblMachineSettingsEditor />);

    await screen.findByTestId('grbl-group-laser_spindle');
    const rateInput = screen.getByLabelText('$110 X-axis max rate');
    fireEvent.change(rateInput, { target: { value: '7500' } });

    expect(screen.getByTestId('grbl-staged-diff')).toBeInTheDocument();
    fireEvent.click(screen.getByTestId('grbl-revert-btn'));
    expect(screen.queryByTestId('grbl-staged-diff')).toBeNull();
    expect(rateInput).toHaveValue('6000');

    // Stage two edits and click Write
    fireEvent.change(rateInput, { target: { value: '7500' } });
    fireEvent.click(screen.getByTestId('grbl-stage-laser-mode-btn'));
    fireEvent.click(screen.getByTestId('grbl-write-btn'));

    await waitFor(() => {
      const writes = mockInvoke.mock.calls.filter(([cmd]) => cmd === 'set_grbl_setting');
      expect(writes).toEqual([
        ['set_grbl_setting', { key: 32, value: 1 }],
        ['set_grbl_setting', { key: 110, value: 7500 }],
      ]);
    });

    // Auto-backup was stored before writing (so backup contains old values $32=0, $110=6000)
    const savedBackups = JSON.parse(window.localStorage.getItem(GRBL_BACKUP_STORAGE_KEY) || '[]');
    expect(savedBackups).toHaveLength(1);
    expect(savedBackups[0].settings.$32).toBe('0');
    expect(savedBackups[0].settings.$110).toBe('6000');
  });

  it.each(['running', 'disconnected', 'error'] as const)('refuses EEPROM writes in %s', async (state) => {
    setupEditor({}, state);
    render(<GrblMachineSettingsEditor />);

    await screen.findByTestId('grbl-group-laser_spindle');
    fireEvent.click(screen.getByTestId('grbl-stage-laser-mode-btn'));
    expect(screen.getByTestId('grbl-write-blocked')).toBeInTheDocument();
    expect(screen.getByTestId('grbl-write-btn')).toBeDisabled();
  });

  it('calibrates $100 steps/mm inline with sanity bounds and stages the result', async () => {
    setupEditor();
    render(<GrblMachineSettingsEditor />);

    await screen.findByTestId('grbl-calibrate-$100');
    fireEvent.click(screen.getByTestId('grbl-calibrate-$100'));

    const req = screen.getByTestId('grbl-calibrate-requested-$100');
    const meas = screen.getByTestId('grbl-calibrate-measured-$100');
    fireEvent.change(req, { target: { value: '100' } });
    fireEvent.change(meas, { target: { value: '10' } });
    expect(screen.getByTestId('grbl-calibrate-error-$100')).toBeInTheDocument();
    expect(screen.getByTestId('grbl-calibrate-stage-$100')).toBeDisabled();

    fireEvent.change(meas, { target: { value: '98.5' } });
    expect(screen.getByTestId('grbl-calibrate-preview-$100')).toHaveTextContent('81.218');
    fireEvent.click(screen.getByTestId('grbl-calibrate-stage-$100'));

    expect(screen.getByTestId('grbl-staged-diff')).toHaveTextContent('81.218');
    expect(mockInvoke.mock.calls.filter(([cmd]) => cmd === 'set_grbl_setting')).toHaveLength(0);
  });

  it('imports .lbset / JSON settings into staged changes without writing immediately', async () => {
    setupEditor();
    render(<GrblMachineSettingsEditor />);

    await screen.findByTestId('grbl-import-file-input');
    const fileInput = screen.getByTestId('grbl-import-file-input') as HTMLInputElement;
    const payload = JSON.stringify({
      Settings: [{ ID: '$110', Value: 4800 }],
    });
    const file = new File([payload], 'backup.lbset', { type: 'application/json' });
    Object.defineProperty(file, 'text', { value: () => Promise.resolve(payload) });

    await act(async () => {
      fireEvent.change(fileInput, { target: { files: [file] } });
    });

    await waitFor(() => {
      expect(screen.getByTestId('grbl-staged-diff')).toHaveTextContent('$110');
      expect(screen.getByTestId('grbl-staged-diff')).toHaveTextContent('4800');
    });
    expect(mockInvoke.mock.calls.filter(([cmd]) => cmd === 'set_grbl_setting')).toHaveLength(0);
  });

  it('expands Serial Advanced in DeviceSettingsDialog and saves serial_dtr_mode and grbl_jog_mode', async () => {
    const { saveProfile } = setupEditor();
    render(<DeviceSettingsDialog onClose={vi.fn()} initialTab="machine" />);

    expect(screen.queryByTestId('serial-advanced-fields')).toBeNull();
    fireEvent.click(await screen.findByTestId('serial-advanced-toggle'));
    expect(screen.getByTestId('serial-advanced-fields')).toBeInTheDocument();

    await chooseOptionByValue('DTR Signal', 'off');
    await chooseOptionByValue('GRBL Jog Mode', 'g91_fallback');

    fireEvent.click(screen.getByTestId('machine-save-btn'));
    await waitFor(() => {
      expect(saveProfile).toHaveBeenCalledWith(
        expect.objectContaining({
          serial_dtr_mode: 'off',
          grbl_jog_mode: 'g91_fallback',
        }),
      );
    });
  });
});
