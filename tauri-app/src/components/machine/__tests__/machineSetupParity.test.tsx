/**
 * Machine setup parity: the machine profile dialog, the preflight check and the
 * connection diagnostics panel must keep every control, message and gate
 * through the restyle. Queries use role and accessible name, label, text or
 * test id, never DOM position or classes. The preflight check is the last
 * check before a job starts: every check outcome, every action and exactly
 * when Continue anyway (the start action) is offered or blocked is pinned here.
 */
import '@testing-library/jest-dom/vitest';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { MachineProfileDialog } from '../MachineProfileDialog';
import { PreflightDialog } from '../PreflightDialog';
import { ConnectionDiagnosticsPanel } from '../../panels/ConnectionDiagnosticsPanel';
import { useMachineStore } from '../../../stores/machineStore';
import { useAppStore } from '../../../stores/appStore';
import { useNotificationStore } from '../../../stores/notificationStore';
import { feedbackService } from '../../../services/feedbackService';
import type { MachineProfile, PreflightReport } from '../../../types/machine';
import type { ConnectionDiagnosticsSnapshot } from '../../../types/feedback';
import { chooseOption, selectedOptionLabel } from '../../../test-utils/selectHelpers';
import { MACHINE_STATE_BANNER_TONE_CLASS } from '../MachineStateBanner';
import { STATE_TONE_TEXT_CLASS } from '../stateColors';

const mockInvoke = vi.fn().mockResolvedValue([]);
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => mockInvoke(...args) }));
vi.mock('@tauri-apps/plugin-dialog', () => ({
  open: vi.fn().mockResolvedValue(null),
  save: vi.fn().mockResolvedValue(null),
}));
vi.mock('../../../services/feedbackService', () => ({
  feedbackService: {
    getConnectionDiagnostics: vi.fn(),
    saveReport: vi.fn(),
    previewReport: vi.fn(),
    submitReport: vi.fn(),
    revealReport: vi.fn(),
  },
}));

const initialMachineState = useMachineStore.getState();
const initialAppState = useAppStore.getState();
const initialNotificationState = useNotificationStore.getState();

beforeEach(() => {
  mockInvoke.mockReset();
  mockInvoke.mockResolvedValue([]);
});

afterEach(() => {
  cleanup();
  useMachineStore.setState(initialMachineState, true);
  useAppStore.setState(initialAppState, true);
  useNotificationStore.setState(initialNotificationState, true);
});

// ---------------------------------------------------------------------------
// Machine profile dialog
// ---------------------------------------------------------------------------

function makeProfile(overrides: Partial<MachineProfile> = {}): MachineProfile {
  return {
    id: 'prof-1', name: 'Diode Machine', bed_width_mm: 400, bed_height_mm: 300,
    max_speed_mm_min: 3000, max_power_percent: 100, s_value_max: 1000, homing_enabled: true,
    default_baud_rate: 115200, firmware_type: 'GRBL', notes: '', origin: 'top_left',
    laser_offset_x: 0, laser_offset_y: 0, enable_laser_offset: false, swap_xy: false,
    selected_camera_id: null, camera_calibration: null, camera_alignment: null,
    job_checklist: false, frame_continuously: false, laser_on_when_framing: false,
    tab_pulse_width_ms: 0, cnc_machine: false, use_constant_power: false, emit_s_every_g1: false,
    use_g0_for_overscan: true, scanning_offsets: [], enable_scanning_offset: false,
    dot_width_mm: 0, enable_dot_width: false,
    ...overrides,
  };
}

const jczProfile = makeProfile({
  id: 'jcz-1', name: 'JCZ Galvo', firmware_type: 'jcz',
  galvo: {
    field_width_mm: 110, field_height_mm: 110, swap_xy: false, flip_x: false, flip_y: false,
    sources: [{ id: 'fiber', kind: 'fiber' }],
  },
});
const bslProfile = makeProfile({ id: 'bsl-1', name: 'BSL Galvo', firmware_type: 'bsl' });
const co2Profile = makeProfile({ id: 'co2-1', name: 'CO2 Ruida', firmware_type: 'ruida', ruida_table_axis: 'z' });

function setProfiles(profiles: MachineProfile[], extra: Record<string, unknown> = {}) {
  const store = {
    saveProfile: vi.fn().mockResolvedValue(undefined),
    deleteProfile: vi.fn().mockResolvedValue(undefined),
    setActiveProfile: vi.fn().mockResolvedValue(undefined),
  };
  useMachineStore.setState({
    profiles,
    activeProfileId: null,
    loadProfiles: vi.fn().mockResolvedValue(undefined),
    ...store,
    ...extra,
  });
  return store;
}

/** The on/off checkbox of a profile row, by its accessible name. */
function rowCheckbox(label: string): HTMLInputElement {
  return screen.getByRole('checkbox', { name: label }) as HTMLInputElement;
}

async function openProfile(name: string, onClose = vi.fn()) {
  render(<MachineProfileDialog onClose={onClose} />);
  fireEvent.click(screen.getByText(name));
  await screen.findByLabelText('Name');
  return onClose;
}

describe('Machine profile dialog parity', () => {
  it('is a named dialog with the list actions and nothing to edit until a profile is picked', () => {
    setProfiles([makeProfile()], { activeProfileId: 'prof-1' });
    render(<MachineProfileDialog onClose={vi.fn()} />);
    expect(screen.getByRole('dialog', { name: 'Machine Profiles' })).toBeInTheDocument();
    expect(screen.getByText('Select a profile to edit')).toBeInTheDocument();
    expect(screen.getByText('(active)')).toBeInTheDocument();
    const item = screen.getByRole('button', { name: /Diode Machine/ });
    expect(item).not.toHaveAttribute('aria-current');
    fireEvent.click(item);
    expect(screen.getByRole('button', { name: /Diode Machine/ })).toHaveAttribute('aria-current', 'true');
    cleanup();
    render(<MachineProfileDialog onClose={vi.fn()} />);
    expect(screen.getByRole('button', { name: 'New' })).toBeEnabled();
    expect(screen.getByRole('button', { name: 'Import' })).toBeEnabled();
    expect(screen.getByRole('button', { name: 'Export' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Close' })).toBeEnabled();
    expect(screen.queryByRole('button', { name: 'Save' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Set Active' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Delete' })).toBeNull();
  });

  it('shows every gantry (diode) field, heading and footer action with its gates', async () => {
    setProfiles([makeProfile({ enable_laser_fire_button: true, enable_dot_width: true, enable_scanning_offset: true,
      scanning_offsets: [{ speed_mm_min: 1000, offset_mm: 0.1 }], camera_calibration: {} as never })]);
    await openProfile('Diode Machine');

    for (const label of ['Name', 'Width (mm)', 'Height (mm)', 'Max Speed (mm/min)', 'Max Power %',
      'S-value Max', 'Firmware', 'Notes', 'Selected Camera', 'Air On G-code', 'Air Off G-code',
      'Air Delay (ms)', 'Start G-code', 'End G-code', 'Fire Power (%)', 'Dot Width (mm)']) {
      expect(screen.getByLabelText(label), label).toBeInTheDocument();
    }
    for (const label of ['Speed Time Unit', 'Baud Rate', 'Origin', 'Air Command', 'Streaming', 'Machine preset']) {
      expect(screen.getByRole('combobox', { name: label }), label).toBeInTheDocument();
    }
    for (const heading of [/^camera metadata$/i, /^output policy$/i, /^capabilities$/i]) {
      expect(screen.getByText(heading)).toBeInTheDocument();
    }
    expect(screen.getAllByText(/^calibration$/i)).toHaveLength(2);
    for (const label of ['Constant Power (M3)', 'Emit S on Every G1', 'Laser-On Framing',
      'Enable Fire button', 'Use G0 for Overscan', 'Supports Z moves', 'Enable Scanning Offset', 'Homing']) {
      expect(rowCheckbox(label), label).toBeInTheDocument();
    }
    for (const heading of ['Camera metadata', 'Output policy', 'Capabilities', 'Calibration']) {
      expect(screen.getByRole('heading', { name: heading }), heading).toBeInTheDocument();
    }
    expect(screen.getByRole('checkbox', { name: 'Enable Dot Width Correction' })).toBeChecked();
    expect(screen.getByRole('checkbox', { name: 'Home on connect' })).not.toBeChecked();
    expect(screen.getByTestId('machine-profile-scanning-offset-table')).toBeInTheDocument();
    expect(screen.getByText('Add Entry')).toBeInTheDocument();
    expect(screen.getByText('Saved')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Clear' })).toBeInTheDocument();
    expect(screen.getByTestId('machine-profile-editor-scroll-region')).toBeInTheDocument();
    expect(screen.getByTestId('machine-preset-panel')).toBeInTheDocument();

    expect(screen.getByRole('button', { name: 'Delete' })).toBeEnabled();
    expect(screen.getByRole('button', { name: 'Set Active' })).toBeEnabled();
    expect(screen.getByRole('button', { name: 'Save' })).toBeEnabled();
    expect(screen.getByRole('button', { name: 'Export' })).toBeEnabled();
  });

  it('keeps the tooltip text of Supports Z moves', async () => {
    setProfiles([makeProfile()]);
    await openProfile('Diode Machine');
    act(() => { fireEvent.focus(rowCheckbox('Supports Z moves')); });
    expect(screen.getByText('Required for Focus Test live actions (Frame, Start)')).toBeInTheDocument();
  });

  it('blocks deleting and re-activating the active profile', async () => {
    setProfiles([makeProfile()], { activeProfileId: 'prof-1' });
    await openProfile('Diode Machine');
    expect(screen.getByRole('button', { name: 'Delete' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Set Active' })).toBeDisabled();
  });

  it('commits each output policy and calibration switch', async () => {
    const { saveProfile } = setProfiles([makeProfile()]);
    await openProfile('Diode Machine');
    expect(screen.queryByLabelText('Fire Power (%)')).toBeNull();
    expect(screen.queryByTestId('machine-profile-scanning-offset-table')).toBeNull();
    expect(screen.queryByLabelText('Z Feed (mm/min)')).toBeNull();
    for (const label of ['Constant Power (M3)', 'Emit S on Every G1', 'Laser-On Framing',
      'Enable Fire button', 'Supports Z moves', 'Enable Scanning Offset']) {
      fireEvent.click(rowCheckbox(label));
    }
    fireEvent.click(rowCheckbox('Use G0 for Overscan'));
    fireEvent.click(rowCheckbox('Homing'));
    expect(screen.getByLabelText('Fire Power (%)')).toBeInTheDocument();
    expect(screen.getByLabelText('Z Feed (mm/min)')).toBeInTheDocument();
    fireEvent.click(screen.getByText('Add Entry'));
    expect(within(screen.getByTestId('machine-profile-scanning-offset-table')).getAllByRole('spinbutton')).toHaveLength(2);
    fireEvent.click(screen.getByRole('button', { name: 'Remove entry' }));
    expect(within(screen.getByTestId('machine-profile-scanning-offset-table')).queryAllByRole('spinbutton')).toHaveLength(0);
    fireEvent.click(screen.getByText('Add Entry'));
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(saveProfile).toHaveBeenCalledWith(expect.objectContaining({
      use_constant_power: true, emit_s_every_g1: true, laser_on_when_framing: true,
      enable_laser_fire_button: true, supports_z_moves: true, enable_scanning_offset: true,
      use_g0_for_overscan: false, homing_enabled: false,
      scanning_offsets: [{ speed_mm_min: 1000, offset_mm: 0.1 }],
    })));
  });

  it('clears saved camera metadata', async () => {
    const { saveProfile } = setProfiles([makeProfile({ camera_calibration: {} as never, camera_alignment: {} as never })]);
    await openProfile('Diode Machine');
    const clears = screen.getAllByRole('button', { name: 'Clear' });
    expect(clears).toHaveLength(2);
    fireEvent.click(clears[0]);
    fireEvent.click(screen.getByRole('button', { name: 'Clear' }));
    expect(screen.queryByRole('button', { name: 'Clear' })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(saveProfile).toHaveBeenCalledWith(expect.objectContaining({
      camera_calibration: null, camera_alignment: null,
    })));
  });

  it('shows the synchronous streaming warning only in synchronous mode', async () => {
    setProfiles([makeProfile()]);
    await openProfile('Diode Machine');
    expect(screen.queryByText(/Synchronous streaming is much slower/)).toBeNull();
    await chooseOption('Streaming', 'Synchronous');
    expect(screen.getByText(/Synchronous streaming is much slower/)).toBeInTheDocument();
  });

  it('picks M8 air assist and keeps custom commands as Custom', async () => {
    setProfiles([makeProfile({ air_assist_on_gcode: 'M7 S1' })]);
    await openProfile('Diode Machine');
    expect(selectedOptionLabel('Air Command')).toBe('Custom');
    await chooseOption('Air Command', 'M8');
    expect((screen.getByLabelText('Air On G-code') as HTMLInputElement).value).toBe('M8');
  });

  it('a CO2 (Ruida) profile shows the lift table instead of Z moves and no G-code air assist', async () => {
    setProfiles([co2Profile]);
    await openProfile('CO2 Ruida');
    expect(screen.getByRole('combobox', { name: 'Ruida lift table axis' })).toBeInTheDocument();
    expect(screen.getByLabelText('Lift table feed (mm/min)')).toBeInTheDocument();
    expect(screen.queryByText('Supports Z moves')).toBeNull();
    expect(screen.queryByRole('combobox', { name: 'Air Command' })).toBeNull();
    expect(screen.queryByLabelText('Air On G-code')).toBeNull();
    await chooseOption('Ruida lift table axis', 'None');
    expect(screen.queryByLabelText('Lift table feed (mm/min)')).toBeNull();
  });

  it.each([
    ['a JCZ galvo', jczProfile],
    ['a BSL galvo', bslProfile],
  ])('%s profile hides the gantry-only fields and sections', async (_kind, profile) => {
    setProfiles([profile]);
    await openProfile(profile.name);
    for (const label of ['Name', 'Width (mm)', 'Height (mm)', 'Max Power %', 'Firmware', 'Notes', 'Selected Camera']) {
      expect(screen.getByLabelText(label), label).toBeInTheDocument();
    }
    expect(screen.getByRole('checkbox', { name: 'Enable Dot Width Correction' })).toBeInTheDocument();
    expect(screen.getByText(/^camera metadata$/i)).toBeInTheDocument();
    expect(screen.queryByLabelText('S-value Max')).toBeNull();
    expect(screen.queryByRole('checkbox', { name: 'Homing' })).toBeNull();
    expect(screen.queryByRole('checkbox', { name: 'Home on connect' })).toBeNull();
    expect(screen.queryByRole('combobox', { name: 'Baud Rate' })).toBeNull();
    expect(screen.queryByRole('combobox', { name: 'Origin' })).toBeNull();
    expect(screen.queryByText(/^output policy$/i)).toBeNull();
    expect(screen.queryByText(/^capabilities$/i)).toBeNull();
    expect(screen.queryByText('Enable Scanning Offset')).toBeNull();
  });

  it('a JCZ galvo profile has no top speed limit; a gantry keeps 50000 mm/min', async () => {
    setProfiles([jczProfile, makeProfile()]);
    await openProfile('JCZ Galvo');
    expect((screen.getByLabelText('Max Speed (mm/min)') as HTMLInputElement).max).toBe('');
    fireEvent.click(screen.getByText('Diode Machine'));
    await waitFor(() => expect((screen.getByLabelText('Max Speed (mm/min)') as HTMLInputElement).max).toBe('50000'));
  });

  it('locks preset preview and apply until the profile is saved, then until edits are saved', async () => {
    setProfiles([]);
    mockInvoke.mockImplementation((cmd: string) => cmd === 'get_machine_profile_presets'
      ? Promise.resolve([{ id: 'p1', version: 1, name: 'Preset One', description: '', advisory_text: '',
        origin: 'bottom_left', firmware_type: 'grbl', default_baud_rate: 115200, bed_width_mm: 400,
        bed_height_mm: 400, max_speed_mm_min: 6000, max_power_percent: 100, s_value_max: 1000,
        homing_enabled: false, use_constant_power: false, emit_s_every_g1: false, use_g0_for_overscan: true,
        air_assist_on_gcode: '', air_assist_off_gcode: '', air_assist_on_delay_ms: 0, job_header_gcode: '',
        job_footer_gcode: '', transfer_mode: 'buffered', preferred_default_origin: 'bottom_left' }])
      : Promise.resolve([]));
    render(<MachineProfileDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByRole('button', { name: 'New' }));
    await screen.findByText(/Save this profile before applying a preset/i);
    expect(screen.getByTestId('machine-preset-preview')).toBeDisabled();
    expect(screen.getByTestId('machine-preset-apply')).toBeDisabled();
  });

  it('validates: a dirty switch, import or close waits behind the unsaved-changes notice', async () => {
    setProfiles([makeProfile(), makeProfile({ id: 'prof-2', name: 'Second' })]);
    const onClose = await openProfile('Diode Machine');
    fireEvent.change(screen.getByLabelText('Name'), { target: { value: 'Edited' } });
    expect(screen.getByRole('button', { name: 'Export' })).toBeDisabled();

    fireEvent.click(screen.getByText('Second'));
    const discard = screen.getByRole('alert');
    expect(discard).toHaveTextContent('Discard unsaved machine profile changes?');
    fireEvent.click(within(discard).getByRole('button', { name: 'Keep Editing' }));
    expect(screen.queryByRole('alert')).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    const prompt = screen.getByRole('alert');
    expect(prompt).toHaveTextContent('Save machine profile changes before closing?');
    expect(within(prompt).getByRole('button', { name: 'Keep Editing' })).toBeInTheDocument();
    expect(within(prompt).getByRole('button', { name: 'Save & Close' })).toBeInTheDocument();
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.click(within(prompt).getByRole('button', { name: 'Discard' }));
    expect(onClose).toHaveBeenCalledOnce();
  });

  it('dismissal: Escape, backdrop and Close all ask first when dirty and close when clean', async () => {
    setProfiles([makeProfile()]);
    const onClose = await openProfile('Diode Machine');
    fireEvent.keyDown(screen.getByRole('dialog'), { key: 'Escape' });
    expect(onClose).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByTestId('machine-profile-dialog-backdrop'));
    expect(onClose).toHaveBeenCalledTimes(2);
    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    expect(onClose).toHaveBeenCalledTimes(3);

    fireEvent.change(screen.getByLabelText('Name'), { target: { value: 'Edited' } });
    fireEvent.keyDown(screen.getByRole('dialog'), { key: 'Escape' });
    expect(onClose).toHaveBeenCalledTimes(3);
    expect(screen.getByText('Save machine profile changes before closing?')).toBeInTheDocument();
  });

  it('opens laser setup from the preset panel', async () => {
    setProfiles([makeProfile()]);
    await openProfile('Diode Machine');
    expect(screen.getByTestId('machine-preset-laser-not-listed')).toBeInTheDocument();
  });
});

// ---------------------------------------------------------------------------
// Preflight check
// ---------------------------------------------------------------------------

const ALL_CHECKS: PreflightReport['checks'] = [
  { category: 'connection', description: 'Session is in Ready state', passed: true, message: 'Connected and ready' },
  { category: 'machine', description: 'Machine is idle', passed: true, message: 'Machine idle' },
  { category: 'machine', description: 'No active alarm', passed: false, message: 'Alarm' },
  { category: 'settings', description: 'Laser mode enabled ($32=1)', passed: true, message: 'Laser mode enabled' },
  { category: 'positioning', description: 'Relative placement was framed at the current position', passed: false,
    message: 'This controller is not homed, so Beam Bench cannot verify physical bed edges. Frame the job after positioning the laser, then recheck before starting.' },
  { category: 'unknown_category', description: 'A check the dialog has no string for', passed: true, message: '' },
];

const OVERSCAN_ADVISORY: NonNullable<PreflightReport['advisories']>[number] = {
  code: 'raster_overscan',
  description: 'Raster acceleration needs more overscan',
  message: 'Increase overscan or reduce speed.',
  recommended_overscan_mm: 16.7,
  recommended_speed_mm_min: 2300,
};

function report(
  outcome: PreflightReport['outcome'],
  checks = ALL_CHECKS,
  advisories: PreflightReport['advisories'] = outcome === 'pass_with_warnings' ? [OVERSCAN_ADVISORY] : [],
): PreflightReport {
  return { outcome, checks, advisories };
}

function renderPreflight(r: PreflightReport, props: Partial<Parameters<typeof PreflightDialog>[0]> = {}) {
  const handlers = {
    onClose: vi.fn(),
    onApplyOverscan: vi.fn(),
    onReduceSpeed: vi.fn(),
    onContinue: vi.fn(),
  };
  render(<PreflightDialog report={r} {...handlers} {...props} />);
  return handlers;
}

/** The click target outside the dialog box (the frame's backdrop). */
function preflightBackdrop(): HTMLElement {
  return screen.queryByTestId('preflight-dialog-backdrop') ?? screen.getByRole('dialog');
}

describe('Preflight check parity', () => {
  it('is a dialog named Preflight Check with each outcome badge', () => {
    renderPreflight(report('pass'));
    expect(screen.getByRole('dialog', { name: 'Preflight Check' })).toBeInTheDocument();
    expect(screen.getByText('Pass')).toBeInTheDocument();
    cleanup();
    renderPreflight(report('pass_with_warnings'));
    expect(screen.getByText('Warnings')).toBeInTheDocument();
    cleanup();
    renderPreflight(report('fail'));
    expect(screen.getByText('Fail')).toBeInTheDocument();
  });

  it('lists every check in order, localized, with a pass or fail mark and its message', () => {
    renderPreflight(report('fail'));
    const descriptions = ['Session is ready', 'Machine is idle', 'No active alarm', 'Laser mode is enabled ($32=1)',
      'Relative placement was framed at the current position', 'A check the dialog has no string for'];
    const body = screen.getByRole('dialog').textContent ?? '';
    let last = -1;
    for (const description of descriptions) {
      expect(screen.getByText(description)).toBeInTheDocument();
      const at = body.indexOf(description);
      expect(at, description).toBeGreaterThan(last);
      last = at;
    }
    for (const category of ['Connection', 'Settings', 'Positioning', 'unknown_category']) {
      expect(screen.getByText(category)).toBeInTheDocument();
    }
    expect(screen.getAllByText('Machine')).toHaveLength(2);
    expect(screen.getByText('Connected and ready')).toBeInTheDocument();
    expect(screen.getByText('Machine idle')).toBeInTheDocument();
    expect(screen.getByText('Alarm')).toBeInTheDocument();
    expect(screen.getByText(/cannot verify the physical bed edges/)).toBeInTheDocument();
    expect(screen.getAllByText('✓')).toHaveLength(4);
    expect(screen.getAllByText('✗')).toHaveLength(2);
  });

  it('draws a failing check in the red alarm tone, a pass green and an advisory amber', () => {
    renderPreflight(report('pass_with_warnings'));
    const failed = screen.getByText('No active alarm').closest('[data-check-passed]')!;
    expect(failed).toHaveAttribute('data-check-passed', 'false');
    expect(failed.className).toContain(MACHINE_STATE_BANNER_TONE_CLASS.alarm);
    expect(within(failed as HTMLElement).getByText('✗').className).toContain(STATE_TONE_TEXT_CLASS.alarm);
    const passed = screen.getByText('Machine is idle').closest('[data-check-passed]')!;
    expect(passed.className).not.toContain('bb-error');
    expect(within(passed as HTMLElement).getByText('✓').className).toContain(STATE_TONE_TEXT_CLASS.ready);
    expect(screen.getByTestId('preflight-advisory-raster_overscan').className).toContain('bb-warning');
    expect(screen.getByText('Warnings').className).toContain('bg-bb-warning');
  });

  it('keeps Close the one teal action; Continue anyway is amber, never teal or red', () => {
    renderPreflight(report('pass_with_warnings'));
    const teal = screen.getAllByRole('button').filter((b) => b.className.includes('bg-bb-accent '));
    expect(teal.map((b) => b.textContent)).toEqual(['Close']);
    const cont = screen.getByRole('button', { name: 'Continue anyway' });
    expect(cont.className).toContain('text-bb-warning');
    expect(cont.className).not.toContain('bb-error');
  });

  it('shows each advisory title and message, and the advisory choice only with warnings', () => {
    renderPreflight(report('pass_with_warnings', ALL_CHECKS, [OVERSCAN_ADVISORY,
      { code: 'speed_limited', description: 'x', message: 'y', recommended_speed_mm_min: 1800 }]));
    expect(screen.getByText('Raster acceleration needs more overscan')).toBeInTheDocument();
    expect(screen.getByText(/needs more acceleration distance/)).toBeInTheDocument();
    expect(screen.getByText('Requested speed exceeds the machine limit')).toBeInTheDocument();
    expect(screen.getByText(/correcting the advisory may improve engraving quality/)).toBeInTheDocument();
  });

  it('a clean pass offers only Close', () => {
    const h = renderPreflight(report('pass'));
    expect(screen.getAllByRole('button')).toEqual([screen.getByRole('button', { name: 'Close' })]);
    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    expect(h.onClose).toHaveBeenCalledOnce();
  });

  it('a failing check blocks the start: only Close, even with advisories and handlers', () => {
    renderPreflight(report('fail', ALL_CHECKS, [OVERSCAN_ADVISORY]));
    expect(screen.queryByRole('button', { name: /continue anyway/i })).toBeNull();
    expect(screen.queryByRole('button', { name: /overscan and recheck/i })).toBeNull();
    expect(screen.queryByRole('button', { name: /mm\/min and recheck/i })).toBeNull();
    expect(screen.queryByText(/correcting the advisory/)).toBeNull();
    expect(screen.getAllByRole('button')).toEqual([screen.getByRole('button', { name: 'Close' })]);
  });

  it('warnings offer both corrections and Continue anyway, each with its handler', () => {
    const h = renderPreflight(report('pass_with_warnings'));
    // The first button is the X in the title bar.
    expect(screen.getAllByRole('button').map((b) => b.textContent)).toEqual([
      '', 'Use 16.7 mm overscan and recheck', 'Use 2300 mm/min and recheck', 'Continue anyway', 'Close',
    ]);
    for (const button of screen.getAllByRole('button')) expect(button).toBeEnabled();
    fireEvent.click(screen.getByRole('button', { name: 'Use 16.7 mm overscan and recheck' }));
    fireEvent.click(screen.getByRole('button', { name: 'Use 2300 mm/min and recheck' }));
    fireEvent.click(screen.getByRole('button', { name: 'Continue anyway' }));
    expect(h.onApplyOverscan).toHaveBeenCalledWith(16.7);
    expect(h.onReduceSpeed).toHaveBeenCalledWith(2300);
    expect(h.onContinue).toHaveBeenCalledOnce();
    expect(h.onClose).not.toHaveBeenCalled();
  });

  it('the check-only variant (no onContinue, as for a galvo check) never offers Continue anyway', () => {
    renderPreflight(report('pass_with_warnings'), { onContinue: undefined });
    expect(screen.queryByRole('button', { name: 'Continue anyway' })).toBeNull();
    expect(screen.getByRole('button', { name: 'Use 16.7 mm overscan and recheck' })).toBeInTheDocument();
  });

  it('hides a correction when its handler or its recommendation is missing', () => {
    renderPreflight(report('pass_with_warnings', ALL_CHECKS, [{ code: 'raster_overscan', description: 'd', message: 'm' }]),
      { onApplyOverscan: undefined });
    expect(screen.queryByRole('button', { name: /overscan and recheck/i })).toBeNull();
    expect(screen.queryByRole('button', { name: /and recheck/i })).toBeNull();
    expect(screen.getByRole('button', { name: 'Continue anyway' })).toBeInTheDocument();
  });

  it('shows the speed correction in inches and seconds for inch users', () => {
    useAppStore.setState({ settings: { display_unit: 'inches', speed_time_unit: 'seconds' } as never });
    renderPreflight(report('pass_with_warnings'));
    expect(screen.getByRole('button', { name: /overscan and recheck/ })).toHaveTextContent('in overscan');
    expect(screen.getByRole('button', { name: /1.5 in\/sec and recheck/ })).toBeInTheDocument();
  });

  it('while busy every action is disabled and nothing dismisses it', () => {
    const h = renderPreflight(report('pass_with_warnings'), { busy: true });
    for (const button of screen.getAllByRole('button')) expect(button).toBeDisabled();
    fireEvent.keyDown(document.body, { key: 'Escape' });
    fireEvent.click(preflightBackdrop());
    expect(h.onClose).not.toHaveBeenCalled();
    expect(h.onContinue).not.toHaveBeenCalled();
  });

  it('Escape and a backdrop click close it when idle; a click inside does not', () => {
    const h = renderPreflight(report('fail'));
    fireEvent.click(screen.getByText('Session is ready'));
    expect(h.onClose).not.toHaveBeenCalled();
    fireEvent.keyDown(document.body, { key: 'Escape' });
    expect(h.onClose).toHaveBeenCalledTimes(1);
    fireEvent.click(preflightBackdrop());
    expect(h.onClose).toHaveBeenCalledTimes(2);
  });
});

// ---------------------------------------------------------------------------
// Connection diagnostics panel
// ---------------------------------------------------------------------------

const disconnected: ConnectionDiagnosticsSnapshot = {
  captured_at: '2026-05-15T12:00:00Z',
  ports_detected: [],
  machine: {
    connected: false, model: null, firmware_version: null, baud_rate: null, port_name: null,
    port_vendor_id: null, port_product_id: null, session_state: 'disconnected', handshake_message: null,
  },
  connection_events: [],
  recent_serial: { tx_hex: '', tx_ascii: '', rx_hex: '', rx_ascii: '' },
  known_issues: [],
};

const connected: ConnectionDiagnosticsSnapshot = {
  ...disconnected,
  ports_detected: [
    { name: '/dev/ttyUSB0', vendor_id: '0x1a86', product_id: '0x7523', in_use_by_beambench: true, available: false },
    { name: '/dev/ttyS0', vendor_id: null, product_id: null, in_use_by_beambench: false, available: true },
  ],
  machine: {
    ...disconnected.machine, connected: true, firmware_version: 'Grbl 1.1h', session_state: 'connected',
    handshake_message: 'Banner received',
  },
  connection_events: Array.from({ length: 8 }, (_, i) => ({
    ts: `2026-05-15T12:00:0${i}Z`, stage: `stage_${i}`, port_name: '/dev/ttyUSB0', baud_rate: 115200,
    message: i === 7 ? 'ok' : null, error: null,
  })),
  recent_serial: { tx_hex: '24 24 0a', tx_ascii: '$$.', rx_hex: '6f 6b 0a', rx_ascii: 'ok.' },
  known_issues: [{ code: 'other_issue', severity: 'warning', message: 'Another program holds the port' }],
};

function lastNotification() {
  const { notifications } = useNotificationStore.getState();
  return notifications[notifications.length - 1];
}

describe('Connection diagnostics parity', () => {
  beforeEach(() => {
    vi.mocked(feedbackService.getConnectionDiagnostics).mockResolvedValue(disconnected);
    vi.mocked(feedbackService.saveReport).mockResolvedValue({ path: '/tmp/report.json', size_bytes: 1 });
  });
  afterEach(() => {
    vi.clearAllMocks();
  });

  it('while loading, then disconnected: state, empty traffic, no ports and both actions', async () => {
    let resolve!: (s: ConnectionDiagnosticsSnapshot) => void;
    vi.mocked(feedbackService.getConnectionDiagnostics).mockReturnValueOnce(new Promise((r) => { resolve = r; }));
    render(<ConnectionDiagnosticsPanel />);
    expect(screen.getByText('Connection Diagnostics')).toBeInTheDocument();
    expect(screen.getByText('Loading...')).toBeInTheDocument();
    expect(screen.getByText('unknown')).toBeInTheDocument();
    await act(async () => { resolve(disconnected); });
    expect(await screen.findByText('No serial ports detected.')).toBeInTheDocument();
    expect(screen.getByText('disconnected')).toBeInTheDocument();
    expect(screen.getByText('No connection attempt recorded.')).toBeInTheDocument();
    for (const heading of ['State', 'TX', 'RX']) {
      expect(screen.getByRole('heading', { name: heading }), heading).toBeInTheDocument();
    }
    expect(screen.getAllByText('None captured')).toHaveLength(2);
    expect(screen.queryByText(/^connection events$/i)).toBeNull();
    for (const header of ['Port', 'VID', 'PID']) expect(screen.getByRole('columnheader', { name: header })).toBeInTheDocument();
    expect(screen.getByRole('columnheader', { name: 'State' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Refresh diagnostics' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Save Diagnostics' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Send to Beam Bench' })).toBeInTheDocument();
  });

  it('with no snapshot after an error it says so and warns', async () => {
    vi.mocked(feedbackService.getConnectionDiagnostics).mockRejectedValueOnce(new Error('nope'));
    render(<ConnectionDiagnosticsPanel />);
    expect(await screen.findByText('No snapshot')).toBeInTheDocument();
    expect(lastNotification()?.type).toBe('warning');
  });

  it('connected with a serial trace: state, firmware, ports, issue, last six events, TX and RX', async () => {
    vi.mocked(feedbackService.getConnectionDiagnostics).mockResolvedValue(connected);
    render(<ConnectionDiagnosticsPanel />);
    expect(await screen.findByText('Grbl 1.1h')).toBeInTheDocument();
    expect(screen.getByText('connected')).toBeInTheDocument();
    expect(screen.getByText('Banner received')).toBeInTheDocument();
    const rows = screen.getAllByRole('row');
    expect(rows).toHaveLength(3);
    expect(within(rows[1]).getByText('/dev/ttyUSB0')).toBeInTheDocument();
    expect(within(rows[1]).getByText('0x1a86')).toBeInTheDocument();
    expect(within(rows[1]).getByText('in use by Beam Bench')).toBeInTheDocument();
    expect(within(rows[2]).getAllByText('-')).toHaveLength(2);
    expect(within(rows[2]).getByText('available')).toBeInTheDocument();
    expect(screen.getByText('Another program holds the port')).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Connection events' })).toBeInTheDocument();
    expect(screen.queryByText(/stage_1\b/)).toBeNull();
    expect(screen.getByText(/stage_2 \/dev\/ttyUSB0 @ 115200/)).toBeInTheDocument();
    expect(screen.getByText(/stage_7 .* - ok/)).toBeInTheDocument();
    expect(screen.getByText('24 24 0a')).toBeInTheDocument();
    expect(screen.getByText('$$.')).toBeInTheDocument();
    expect(screen.getByText('6f 6b 0a')).toBeInTheDocument();
    expect(screen.getByText('ok.')).toBeInTheDocument();
  });

  it('writes a state with underscores as words', async () => {
    vi.mocked(feedbackService.getConnectionDiagnostics).mockResolvedValue({
      ...disconnected, machine: { ...disconnected.machine, session_state: 'handshake_failed', handshake_message: 'No GRBL response.' },
    });
    render(<ConnectionDiagnosticsPanel />);
    expect(await screen.findByText('handshake failed')).toBeInTheDocument();
    expect(screen.getByText('No GRBL response.')).toBeInTheDocument();
  });

  it('Refresh fetches a new snapshot', async () => {
    render(<ConnectionDiagnosticsPanel />);
    await screen.findByText('No serial ports detected.');
    vi.mocked(feedbackService.getConnectionDiagnostics).mockResolvedValue(connected);
    fireEvent.click(screen.getByRole('button', { name: 'Refresh diagnostics' }));
    expect(await screen.findByText('Grbl 1.1h')).toBeInTheDocument();
  });

  it('Save Diagnostics saves a connectivity report and confirms the path', async () => {
    render(<ConnectionDiagnosticsPanel />);
    await screen.findByText('No serial ports detected.');
    fireEvent.click(screen.getByRole('button', { name: 'Save Diagnostics' }));
    await waitFor(() => expect(feedbackService.saveReport).toHaveBeenCalledWith(expect.objectContaining({
      kind: 'connectivity', include_project_file: false,
      source_context: expect.objectContaining({ source: 'diagnostics_panel' }),
    })));
    await waitFor(() => expect(lastNotification()?.type).toBe('success'));
    expect(lastNotification()?.message).toContain('/tmp/report.json');
  });

  it('Send to Beam Bench opens a connectivity report', async () => {
    const handler = vi.fn();
    window.addEventListener('beam-bench-open-feedback-report', handler);
    try {
      render(<ConnectionDiagnosticsPanel />);
      await screen.findByText('No serial ports detected.');
      fireEvent.click(screen.getByRole('button', { name: 'Send to Beam Bench' }));
      expect(handler).toHaveBeenCalledWith(expect.objectContaining({
        detail: expect.objectContaining({ kind: 'connectivity', title: 'Connection problem' }),
      }));
    } finally {
      window.removeEventListener('beam-bench-open-feedback-report', handler);
    }
  });
});
