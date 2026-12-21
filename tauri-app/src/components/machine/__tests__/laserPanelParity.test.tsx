/**
 * Laser panel parity: every control of the Laser Control panel must survive
 * the Run mode restyle with its name, test id and gates. Queries use role and
 * accessible name, label or test id only, never DOM position, so the panel can
 * be regrouped without touching this file. Lines that depend on names a later
 * task introduces are `it.todo` until that task.
 */
import '@testing-library/jest-dom/vitest';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { LaserPanel } from '../LaserPanel';
import { BSL_TOOLS_OPEN_KEY } from '../BslBoardPanel';
import { STATE_TONE_DOT_CLASS, STATE_TONE_TEXT_CLASS } from '../stateColors';
import { useMachineStore } from '../../../stores/machineStore';
import { usePreviewStore } from '../../../stores/previewStore';
import { useProjectStore } from '../../../stores/projectStore';
import { useUiStore } from '../../../stores/uiStore';
import { useAppStore } from '../../../stores/appStore';
import { useJobRecoveryStore } from '../../../stores/jobRecoveryStore';
import { useRemoteHostStore } from '../../../stores/remoteHostStore';
import { machineService } from '../../../services/machineService';
import { chooseOptionByValue, selectedOptionLabel } from '../../../test-utils/selectHelpers';
import type { DeviceCapabilities } from '../../../types/machine';
import {
  makeJobProgress,
  makeMachineProfile,
  makeMachineStatus,
  makeProject,
} from '../../../test-utils/projectFixtures';

vi.mock('../../../hooks/useMachinePolling', () => ({ useMachinePolling: vi.fn() }));

vi.mock('../../../services/machineService', () => ({
  machineService: {
    bslStatusAvailable: vi.fn().mockResolvedValue(false),
    bslWorkLightConfigured: vi.fn().mockResolvedValue(false),
    setBslWorkLight: vi.fn(),
    checkBslStop: vi.fn(),
    readBslBoardStatus: vi.fn(),
    readBslInputs: vi.fn(),
    readBslAxes: vi.fn(),
    stepBslLift: vi.fn(),
    bslFocusReference: vi.fn().mockResolvedValue({ height_table: true, sources: ['fiber'] }),
    rehearseBslFrame: vi.fn(),
    rehearseBslArtwork: vi.fn(),
    home: vi.fn().mockResolvedValue(undefined),
    unlock: vi.fn().mockResolvedValue(undefined),
    frameJob: vi.fn().mockResolvedValue(undefined),
    startJob: vi.fn().mockResolvedValue(undefined),
    pauseJob: vi.fn().mockResolvedValue(undefined),
    resumeJob: vi.fn().mockResolvedValue(undefined),
    cancelJob: vi.fn().mockResolvedValue(undefined),
    finishFraming: vi.fn().mockResolvedValue(undefined),
    emergencyStop: vi.fn().mockResolvedValue(undefined),
    getSessionState: vi.fn().mockResolvedValue('ready'),
    setWorkOrigin: vi.fn().mockResolvedValue([10, 20]),
    runPreflightCheck: vi.fn().mockResolvedValue({ outcome: 'pass', checks: [] }),
    setActiveProfile: vi.fn().mockResolvedValue(undefined),
    setFeedOverride: vi.fn().mockResolvedValue(undefined),
    setSpindleOverride: vi.fn().mockResolvedValue(undefined),
    resetAllOverrides: vi.fn().mockResolvedValue(undefined),
  },
}));

vi.mock('../../../services/previewService', () => ({
  previewService: {
    exportGcode: vi.fn().mockResolvedValue('ok'),
    generatePreview: vi.fn().mockResolvedValue(null),
    cancelPlanning: vi.fn(),
  },
}));

vi.mock('../../../services/remoteHostService', () => ({
  remoteHostService: {
    request: vi.fn(),
    status: vi.fn(),
    settings: vi.fn(),
    review: vi.fn(),
    configure: vi.fn(),
    prepare: vi.fn(),
  },
}));

vi.mock('../PreflightDialog', () => ({
  PreflightDialog: () => <div data-testid="preflight-dialog">Preflight</div>,
}));

vi.mock('../../dialogs/DeviceSettingsDialog', () => ({
  DeviceSettingsDialog: () => <div data-testid="devices-dialog">Devices</div>,
}));

vi.mock('../../dialogs/PreviewWindow', () => ({ PreviewWindow: () => <div /> }));

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null) }));
vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn().mockReturnValue(new Promise(() => {})),
}));

const initialMachineState = useMachineStore.getState();
const initialPreviewState = usePreviewStore.getState();
const initialProjectState = useProjectStore.getState();
const initialUiState = useUiStore.getState();
const initialAppState = useAppStore.getState();
const initialRecoveryState = useJobRecoveryStore.getState();
const initialRemoteState = useRemoteHostStore.getState();

const GRBL_CAPABILITIES: DeviceCapabilities = {
  can_home: true,
  can_jog: true,
  can_jog_continuous: true,
  can_unlock: true,
  can_pause_resume: true,
  can_set_origin: true,
  can_frame: true,
  can_run_job: true,
  reports_absolute_position: true,
  can_manual_fire: true,
  can_adjust_overrides: true,
  supports_rotary: false,
  supports_cylinder: false,
  supports_camera_alignment: false,
};

export type Fixture = () => void;

/** A GRBL laser, connected and idle, with a project placed at a saved User Origin. */
export const connectedIdle: Fixture = () => {
  useMachineStore.setState({
    sessionState: 'ready',
    machineStatus: makeMachineStatus({ run_state: 'idle' }),
    capabilities: GRBL_CAPABILITIES,
    profiles: [makeMachineProfile()],
    activeProfileId: 'profile-1',
    jobProgress: null,
  });
  useProjectStore.setState({
    project: makeProject({ start_from: 'user_origin', user_origin: [10, 20], job_origin: 'center' }),
  });
  usePreviewStore.setState({ state: 'current' });
};

export const disconnected: Fixture = () => {
  connectedIdle();
  useMachineStore.setState({ sessionState: 'disconnected', machineStatus: null, capabilities: null });
};

export const running: Fixture = () => {
  connectedIdle();
  useMachineStore.setState({
    sessionState: 'running',
    machineStatus: makeMachineStatus({ run_state: 'run' }),
    jobProgress: makeJobProgress({ state: 'running', total_lines: 100, acknowledged_lines: 40 }),
  });
};

export const paused: Fixture = () => {
  connectedIdle();
  useMachineStore.setState({
    sessionState: 'paused',
    machineStatus: makeMachineStatus({ run_state: 'hold' }),
    jobProgress: makeJobProgress({ state: 'paused', total_lines: 100, acknowledged_lines: 60 }),
  });
};

export const alarm: Fixture = () => {
  connectedIdle();
  useMachineStore.setState({
    sessionState: 'alarm',
    machineStatus: makeMachineStatus({ run_state: 'alarm' }),
  });
};

/** A connected Gweike G3 with lens maps, a lift and a saved focus source. */
export const galvoBsl: Fixture = () => {
  connectedIdle();
  vi.mocked(machineService.bslStatusAvailable).mockResolvedValue(true);
  useProjectStore.setState({ project: makeProject({ start_from: 'absolute_coords' }) });
  useMachineStore.setState({
    runtimeControllerModel: 'bsl',
    capabilities: { ...GRBL_CAPABILITIES, can_run_job: true, can_frame: false },
    activeProfileId: 'bsl',
    profiles: [makeMachineProfile({
      id: 'bsl',
      firmware_type: 'bsl',
      galvo: {
        field_width_mm: 110, field_height_mm: 110,
        g3_z_axis_index: 1, g3_lift_half_mm_pulses: 3200,
        sources: [{ id: 'fiber', name: 'Fiber' }],
      } as never,
    })],
  });
};

/** A galvo laser whose profile has no lens maps yet: status and Stop only. */
export const bslStatusOnly: Fixture = () => {
  galvoBsl();
  useMachineStore.setState({
    capabilities: { ...GRBL_CAPABILITIES, can_run_job: false, can_frame: false },
  });
};

export const remoteHost: Fixture = () => {
  useMachineStore.setState({ sessionState: 'disconnected' });
  useProjectStore.setState({ project: makeProject() });
  useRemoteHostStore.setState({ enabled: true });
};

export const rotary: Fixture = () => {
  connectedIdle();
  useMachineStore.setState({
    profiles: [makeMachineProfile({ rotary_enabled: true })],
  });
};

export const recoveryPending: Fixture = () => {
  connectedIdle();
  useJobRecoveryStore.setState({
    summary: {
      job_id: 'j1', project_name: 'Sign', percent_done: 40,
      stopped_at: '2026-12-11T10:00:00Z', blocker: null,
    },
  });
};

export const lastJobFailed: Fixture = () => {
  connectedIdle();
  useMachineStore.setState({ lastJobFailure: 'Controller reported an alarm' });
};

export async function renderLaser(fixture: Fixture) {
  fixture();
  let result!: ReturnType<typeof render>;
  // Galvo cards look up this computer's access on mount; let that settle.
  await act(async () => {
    result = render(<LaserPanel />);
  });
  return result;
}

function button(name: string | RegExp) {
  return screen.getByRole('button', { name }) as HTMLButtonElement;
}

beforeEach(() => {
  localStorage.setItem(BSL_TOOLS_OPEN_KEY, '1');
});

afterEach(() => {
  cleanup();
  localStorage.clear();
  vi.clearAllMocks();
  vi.mocked(machineService.bslStatusAvailable).mockResolvedValue(false);
  useMachineStore.setState(initialMachineState, true);
  usePreviewStore.setState(initialPreviewState, true);
  useProjectStore.setState(initialProjectState, true);
  useUiStore.setState(initialUiState, true);
  useAppStore.setState(initialAppState, true);
  useJobRecoveryStore.setState(initialRecoveryState, true);
  useRemoteHostStore.setState(initialRemoteState, true);
});

describe('Laser panel parity: connected and idle', () => {
  it('3.1 laser connection selector, locked while a local session is connected, and the remote hint', async () => {
    await renderLaser(connectedIdle);
    const mode = screen.getByRole('combobox', { name: 'Laser connection' });
    expect(mode).toBeDisabled();
    expect(mode).toHaveTextContent('This computer');
    expect(screen.queryByText(/Disconnect the laser from this computer/)).toBeNull();
    fireEvent.focus(screen.getByRole('group', { name: 'Laser connection' }));
    expect(screen.getByRole('tooltip')).toHaveTextContent('Disconnect the laser from this computer before choosing a remote host.');
  });

  it('3.2 connection state row with the detailed label', async () => {
    await renderLaser(connectedIdle);
    expect(within(screen.getByTestId('connection-bar')).getByText('Connected')).toBeInTheDocument();
  });

  it('3.3 Start, Pause and Stop with their gates; no galvo-only Job heading', async () => {
    await renderLaser(connectedIdle);
    expect(screen.getByTestId('start-button')).toBeEnabled();
    expect(screen.getByTestId('start-button')).toHaveAccessibleName('Start');
    expect(screen.getByTestId('pause-button')).toBeDisabled();
    expect(screen.getByTestId('pause-button')).toHaveAccessibleName('Pause');
    expect(screen.getByTestId('stop-button')).toBeDisabled();
    expect(screen.getByTestId('stop-button')).toHaveAccessibleName('Stop');
    expect(within(screen.getByTestId('job-buttons')).getByTestId('pause-button')).toBeInTheDocument();
    expect(within(screen.getByTestId('job-buttons')).getByTestId('stop-button')).toBeInTheDocument();
    expect(screen.queryByTestId('resume-button')).toBeNull();
    expect(screen.queryByRole('heading', { name: 'Job' })).toBeNull();
    expect(screen.queryByRole('progressbar')).toBeNull();
  });

  it('3.7 Frame, frame mode, laser-on toggle and frame speed', async () => {
    await renderLaser(connectedIdle);
    expect(screen.getByTestId('frame-button')).toBeEnabled();
    expect(screen.getByTestId('frame-button')).toHaveTextContent('Frame');
    expect(within(screen.getByTestId('frame-mode-toggle')).getByRole('radio', { name: 'Box' })).toHaveAttribute('aria-checked', 'true');
    expect(screen.getByTestId('laser-frame-toggle')).not.toBeChecked();
    expect(screen.getByRole('checkbox', { name: 'Frame: Laser On' })).toBe(screen.getByTestId('laser-frame-toggle'));
    expect(screen.getByRole('spinbutton', { name: /Frame speed/ })).toBeEnabled();
  });

  it('3.7 the two-click frame confirm shows its warning', async () => {
    await renderLaser(connectedIdle);
    fireEvent.click(screen.getByTestId('frame-button'));
    expect(screen.getByTestId('frame-button')).toHaveTextContent('Confirm Frame');
    expect(screen.getByText(/Frame will move laser head around project bounds/)).toBeInTheDocument();
  });

  it('3.8 Show Last Position, Optimization and Save GCode; no progress or overrides without a job', async () => {
    await renderLaser(connectedIdle);
    expect(screen.getByTestId('show-last-position-button')).toHaveAccessibleName('Show Last Position');
    expect(screen.getByTestId('optimization-settings-button')).toHaveAccessibleName('Optimization...');
    expect(screen.getByTestId('save-gcode-button')).toHaveTextContent('Save GCode');
    expect(screen.queryByRole('button', { name: 'Reset All Overrides' })).toBeNull();
  });

  it('3.9 the optimization dialog keeps every option and its footer', async () => {
    await renderLaser(connectedIdle);
    fireEvent.click(screen.getByTestId('optimization-settings-button'));
    const dialog = screen.getByTestId('optimization-modal');
    for (const id of [
      'optimization-enabled', 'order-by-layer', 'order-by-group', 'order-by-priority',
      'inner-first', 'direction-order-select', 'choose-best-start', 'choose-corners',
      'choose-best-direction', 'reduce-travel', 'hide-backlash', 'reduce-direction-changes',
      'remove-overlapping', 'start-point-checkbox', 'finish-position-select',
    ]) {
      expect(within(dialog).getByTestId(id), id).toBeInTheDocument();
    }
    expect(within(dialog).getByRole('button', { name: 'OK' })).toBeInTheDocument();
    expect(within(dialog).getByRole('button', { name: 'Cancel' })).toBeInTheDocument();
  });

  it('3.10 machine profile, Manage Machine Profiles, Start From status and Job Origin', async () => {
    await renderLaser(connectedIdle);
    expect(screen.getByRole('combobox', { name: 'Machine profile' })).toBeDisabled();
    expect(screen.getByTestId('devices-button')).toHaveAccessibleName('Manage Machine Profiles...');
    const status = screen.getByTestId('start-from-status');
    expect(status).toHaveAttribute('role', 'status');
    expect(within(status).getByText(/Saved at X 10.0, Y 20.0 mm/)).toBeInTheDocument();
    expect(within(status).getByRole('button', { name: 'Set here' })).toBeEnabled();
    expect(within(status).getByRole('button', { name: 'Positioning help' })).toBeInTheDocument();
    expect(screen.getByText('Job Origin')).toBeInTheDocument();
    expect(status).toHaveTextContent(/Job Origin · (Top|Center|Bottom)/);
    for (const name of [
      'Top left', 'Top center', 'Top right', 'Center left', 'Center', 'Center right',
      'Bottom left', 'Bottom center', 'Bottom right',
    ]) {
      expect(screen.getByRole('radio', { name }), name).toBeEnabled();
    }
    expect(screen.getByRole('radio', { name: 'Center' })).toHaveAttribute('aria-checked', 'true');
    fireEvent.click(screen.getByTestId('devices-button'));
    expect(screen.getByTestId('devices-dialog')).toBeInTheDocument();
  });

  it.each([running, paused])('locks placement edits during a job (%s)', async (fixture) => {
    await renderLaser(fixture);
    expect(screen.getByRole('combobox', { name: 'Start From' })).toBeDisabled();
    expect(screen.getByRole('radio', { name: 'Center' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Set here' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Positioning help' })).toBeEnabled();
  });

  it('directs a galvo project to absolute placement without asking for an unavailable anchor', async () => {
    await renderLaser(() => {
      galvoBsl();
      useProjectStore.setState({ project: makeProject({ start_from: 'user_origin' }) });
    });
    expect(screen.getByTestId('start-from-status')).toHaveTextContent('For a galvo, select Absolute Coords.');
    expect(screen.queryByRole('button', { name: 'Set here' })).toBeNull();
    expect(screen.queryByRole('radiogroup', { name: 'Job Origin' })).toBeNull();
  });

  it('3.10 Start From is a select named "Start From"', async () => {
    const setStartFrom = vi.fn().mockResolvedValue(undefined);
    await renderLaser(() => {
      connectedIdle();
      useProjectStore.setState({ setStartFrom });
    });
    expect(selectedOptionLabel('Start From')).toBe('User Origin');
    await chooseOptionByValue('Start From', 'current_position');
    expect(setStartFrom).toHaveBeenCalledWith('current_position');
  });

  it('3.10 Placement heading groups profile, Start From, Job Origin and Manage Machine Profiles', async () => {
    await renderLaser(connectedIdle);
    const heading = screen.getByRole('heading', { name: 'Placement' });
    const section = heading.closest('[data-laser-region="machine"]') as HTMLElement;
    expect(section).not.toBeNull();
    expect(within(section).getByTestId('profile-select')).toBe(
      screen.getByRole('combobox', { name: 'Machine profile' }),
    );
    expect(within(section).getByRole('combobox', { name: 'Start From' })).toBeInTheDocument();
    expect(within(section).getByTestId('start-from-status')).toBeInTheDocument();
    expect(within(section).getByRole('radiogroup', { name: 'Job Origin' })).toBeInTheDocument();
    expect(within(section).getByTestId('devices-button')).toBeInTheDocument();
  });

  it('3.7 Frame section heading and Box / Outline segmented control', async () => {
    await renderLaser(connectedIdle);
    expect(screen.getByRole('heading', { name: 'Frame' })).toBeInTheDocument();
    const mode = within(screen.getByTestId('frame-mode-toggle')).getByRole('radiogroup', { name: 'Frame shape' });
    const box = within(mode).getByRole('radio', { name: 'Box' });
    const outline = within(mode).getByRole('radio', { name: 'Outline' });
    expect(box).toHaveAttribute('aria-checked', 'true');
    fireEvent.click(outline);
    expect(outline).toHaveAttribute('aria-checked', 'true');
    expect(box).toHaveAttribute('aria-checked', 'false');
    // Trace is for a galvo's positioning light: a moving head is not offered it.
    expect(within(mode).queryByRole('radio', { name: 'Trace' })).toBeNull();
  });

  it('3.8 Overrides section heading in the Laser panel', async () => {
    await renderLaser(running);
    expect(screen.getByRole('heading', { name: 'Overrides' })).toBeInTheDocument();
  });
});

describe('Laser panel parity: machine states', () => {
  it('disconnected: no job buttons or frame controls, profile selectable', async () => {
    await renderLaser(disconnected);
    expect(screen.getByRole('combobox', { name: 'Laser connection' })).toBeEnabled();
    expect(within(screen.getByTestId('connection-bar')).getByText('Disconnected')).toBeInTheDocument();
    expect(screen.queryByTestId('job-buttons')).toBeNull();
    expect(screen.queryByTestId('start-button')).toBeNull();
    expect(screen.queryByTestId('frame-button')).toBeNull();
    expect(screen.queryByTestId('save-gcode-button')).toBeNull();
    expect(screen.getByRole('combobox', { name: 'Machine profile' })).toBeEnabled();
    expect(
      screen.queryByText('Disconnect the laser from this computer before choosing a remote host.'),
    ).toBeNull();
  });

  it('running: progress, lines, Pause and Stop live, overrides shown, framing hidden', async () => {
    await renderLaser(running);
    expect(within(screen.getByTestId('connection-bar')).getByText('Running')).toBeInTheDocument();
    expect(within(screen.getByTestId('connection-bar')).getByText('40 / 100 lines')).toBeInTheDocument();
    expect(screen.getByRole('progressbar')).toBeInTheDocument();
    expect(screen.getByTestId('pause-button')).toBeEnabled();
    expect(screen.getByTestId('stop-button')).toBeEnabled();
    expect(screen.getByTestId('start-button')).toBeDisabled();
    expect(screen.getByText('Overrides')).toBeInTheDocument();
    expect(button('Reset All Overrides')).toBeInTheDocument();
    expect(screen.queryByTestId('frame-mode-toggle')).toBeNull();
  });

  it('paused: Resume replaces Start, Stop live, Pause off', async () => {
    await renderLaser(paused);
    expect(screen.getByTestId('resume-button')).toBeEnabled();
    expect(screen.getByTestId('resume-button')).toHaveAccessibleName('Resume');
    expect(screen.queryByTestId('start-button')).toBeNull();
    expect(screen.getByTestId('pause-button')).toBeDisabled();
    expect(screen.getByTestId('stop-button')).toBeEnabled();
    expect(button('Reset All Overrides')).toBeInTheDocument();
  });

  it('paused without pause support: no Pause or Resume, Stop stays', async () => {
    await renderLaser(() => {
      paused();
      useMachineStore.setState({ capabilities: { ...GRBL_CAPABILITIES, can_pause_resume: false } });
    });
    expect(screen.queryByTestId('pause-button')).toBeNull();
    expect(screen.queryByTestId('resume-button')).toBeNull();
    expect(within(screen.getByTestId('job-buttons')).getByTestId('stop-button')).toBeEnabled();
  });

  it('alarm: the state row says Alarm, Start and Frame are off', async () => {
    await renderLaser(alarm);
    expect(within(screen.getByTestId('connection-bar')).getByText('Alarm')).toBeInTheDocument();
    expect(screen.getByTestId('start-button')).toBeDisabled();
    expect(screen.getByTestId('frame-button')).toBeDisabled();
  });
});

describe('Laser panel parity: machine variants', () => {
  it('galvoBsl: Job heading, Focus, Frame, Light and door; no service tools or gantry-only controls', async () => {
    await renderLaser(galvoBsl);
    const job = screen.getByRole('region', { name: 'Job' });
    expect(within(job).getByRole('heading', { name: 'Job' })).toBeInTheDocument();
    const summary = within(job).getByTestId('marking-summary');
    expect(summary.querySelector('summary')).toHaveTextContent('Planned source');
    expect(summary.querySelector('details')).not.toHaveAttribute('open');
    expect(within(job).getByTestId('start-button')).toBeInTheDocument();
    expect(within(job).getByTestId('stop-button')).toBeInTheDocument();
    expect(screen.getByRole('region', { name: 'Focus' })).toBeInTheDocument();
    expect(screen.getByRole('region', { name: 'Light and door' })).toBeInTheDocument();
    expect(screen.queryByRole('region', { name: 'Service tools' })).toBeNull();
    expect(screen.getByRole('region', { name: 'Options' })).toBeInTheDocument();
    expect(screen.getByRole('region', { name: 'Machine' })).toBeInTheDocument();
    expect(screen.getByTestId('bsl-console')).toBeInTheDocument();
    expect(button('Check job')).toBeInTheDocument();
    expect(screen.queryByTestId('show-last-position-button')).toBeNull();
    expect(screen.queryByTestId('save-gcode-button')).toBeNull();
    expect(screen.queryByText('Job Origin')).toBeNull();
    expect(screen.queryByTestId('start-from-status')).toBeNull();
  });

  it.each([
    [false, false, false],
    [true, false, false],
    [null, false, true],
    [null, true, false],
  ] as const)('offers door comparison only for a missing alarm level (high %s, disabled %s)', async (high, disabled, show) => {
    await renderLaser(() => {
      galvoBsl();
      const profile = useMachineStore.getState().profiles[0];
      useMachineStore.setState({ profiles: [{
        ...profile, galvo: { ...profile.galvo!, cover_input_bit: 7, cover_alarm_high: high, cover_check_disabled: disabled },
      }] });
    });
    expect(screen.queryByRole('button', { name: 'Read inputs' })).toBeNull();
    expect(screen.queryByText(/SDK bit/)).toBeNull();
    expect(Boolean(screen.queryByText('Compare cover positions'))).toBe(show);
    expect(button('Check job')).toBeEnabled();
  });

  it('galvoBsl in alarm: the state row is the alarm indication, in the alarm colour', async () => {
    await renderLaser(() => {
      galvoBsl();
      useMachineStore.setState({ sessionState: 'alarm', machineStatus: makeMachineStatus({ run_state: 'alarm' }) });
    });
    const label = within(screen.getByTestId('connection-bar')).getByText('Alarm');
    expect(label.className).toContain(STATE_TONE_TEXT_CLASS.alarm);
  });

  it('bslStatusOnly: the note and a lone Stop, no job buttons', async () => {
    await renderLaser(bslStatusOnly);
    expect(screen.getByTestId('bsl-status-only')).toHaveAttribute('role', 'note');
    expect(screen.queryByTestId('job-buttons')).toBeNull();
    expect(screen.queryByTestId('start-button')).toBeNull();
    expect(screen.queryByTestId('pause-button')).toBeNull();
    expect(screen.getAllByTestId('stop-button')).toHaveLength(1);
    expect(screen.getByTestId('stop-button')).toBeEnabled();
  });

  it('remoteHost: the host panel replaces the local panel', async () => {
    await renderLaser(remoteHost);
    expect(screen.getByTestId('remote-host-panel')).toBeInTheDocument();
    expect(screen.getByRole('combobox', { name: 'Laser connection' })).toHaveTextContent('Remote host');
    expect(screen.queryByTestId('connection-bar')).toBeNull();
    expect(screen.queryByTestId('start-button')).toBeNull();
  });

  it('rotary: Start From is locked with the rotary note', async () => {
    await renderLaser(rotary);
    expect(screen.getByTestId('start-from-rotary-note')).toHaveTextContent(
      'Rotary Mode is on, so jobs start where the laser head is.',
    );
  });

  it('recoveryPending: the continue card with Continue and Discard, then Start Here while choosing', async () => {
    await renderLaser(recoveryPending);
    const card = screen.getByTestId('continue-job-card');
    expect(card).toHaveTextContent('Sign stopped 40% of the way through.');
    expect(within(card).getByRole('button', { name: 'Continue where it stopped' })).toBeEnabled();
    expect(within(card).getByRole('button', { name: 'Discard' })).toBeEnabled();
    act(() => useJobRecoveryStore.setState({ phase: 'choosing' }));
    expect(within(card).getByRole('button', { name: 'Start Here' })).toBeEnabled();
    expect(within(card).getByText("Check that the material hasn't moved.")).toBeInTheDocument();
    expect(within(card).queryByRole('button', { name: 'Continue where it stopped' })).toBeNull();
    expect(within(card).getByRole('button', { name: 'Discard' })).toBeInTheDocument();
  });

  it('lastJobFailed: the failure alert with Dismiss', async () => {
    await renderLaser(lastJobFailed);
    const failure = screen.getByTestId('last-job-failure');
    expect(failure).toHaveAttribute('role', 'alert');
    expect(failure).toHaveTextContent('The last job stopped: Controller reported an alarm');
    fireEvent.click(within(failure).getByRole('button', { name: 'Dismiss' }));
    expect(screen.queryByTestId('last-job-failure')).toBeNull();
  });
});

describe('Laser panel look: state, job controls and progress', () => {
  it('Start is the teal hero action, never green', async () => {
    await renderLaser(connectedIdle);
    const start = screen.getByTestId('start-button');
    expect(start.className).toContain('bg-bb-accent');
    expect(start.className).toContain('h-[38px]');
    expect(start.className).not.toContain('bg-bb-success');
    expect(start.textContent).toBe('Start');
    expect(start.querySelector('svg')).not.toBeNull();
  });

  it('Pause and Stop carry icons and no glyph prefix; Stop is a red outline, not solid', async () => {
    await renderLaser(running);
    const pause = screen.getByTestId('pause-button');
    const stop = screen.getByTestId('stop-button');
    expect(pause.textContent).toBe('Pause');
    expect(stop.textContent).toBe('Stop');
    expect(pause.querySelector('svg')).not.toBeNull();
    expect(stop.querySelector('svg')).not.toBeNull();
    expect(stop.className).toContain('text-bb-error-fg');
    expect(stop.className).toContain('rgb(var(--bb-error)/0.55)');
    expect(stop.className).not.toMatch(/(^|\s)bg-bb-error(\s|$)/);
  });

  it('paused shows the amber hero Resume and no Start', async () => {
    await renderLaser(paused);
    const resume = screen.getByTestId('resume-button');
    expect(resume.className).toContain('bg-bb-warning');
    expect(resume.className).toContain('text-bb-on-warning');
    expect(resume.className).toContain('h-[38px]');
    expect(resume.className).not.toMatch(/bb-accent|bb-success/);
    expect(resume.textContent).toBe('Resume');
    expect(screen.queryByTestId('start-button')).toBeNull();
  });

  it('the state row is a toned dot and label, not a gradient bar', async () => {
    await renderLaser(connectedIdle);
    const row = screen.getByTestId('connection-bar');
    expect(row.className).not.toMatch(/gradient|from-|green-500/);
    expect(row.querySelector(`.${STATE_TONE_DOT_CLASS.ready.split(' ')[0]}`)).not.toBeNull();
  });

  it('alarm colours the state label and dot red', async () => {
    await renderLaser(alarm);
    const row = screen.getByTestId('connection-bar');
    expect(within(row).getByText('Alarm').className).toContain(STATE_TONE_TEXT_CLASS.alarm);
    expect(row.querySelector('.bg-bb-error')).not.toBeNull();
  });

  it('shows a controller hold in amber', async () => {
    await renderLaser(paused);
    const row = screen.getByTestId('connection-bar');
    expect(within(row).getByText('Hold').className).toContain(STATE_TONE_TEXT_CLASS.paused);
  });

  it('running shows a progressbar at the acknowledged percentage with a teal fill', async () => {
    await renderLaser(running);
    const bar = screen.getByRole('progressbar');
    expect(bar).toHaveAttribute('aria-valuenow', '40');
    expect(screen.getByText('40%')).toBeInTheDocument();
    const fill = screen.getByTestId('job-progress-fill');
    expect(fill.className).toContain(STATE_TONE_DOT_CLASS.running);
    expect(fill.className).not.toContain('animate-pulse');
  });

  it('paused fill uses the paused tone', async () => {
    await renderLaser(paused);
    expect(screen.getByRole('progressbar')).toHaveAttribute('aria-valuenow', '60');
    expect(screen.getByTestId('job-progress-fill').className).toContain(STATE_TONE_DOT_CLASS.paused);
  });

  it('progress sits above Start, and Start above Pause and Stop', async () => {
    await renderLaser(running);
    const bar = screen.getByRole('progressbar');
    const start = screen.getByTestId('start-button');
    const jobButtons = screen.getByTestId('job-buttons');
    expect(bar.compareDocumentPosition(start) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(start.compareDocumentPosition(jobButtons) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(within(jobButtons).queryByTestId('start-button')).toBeNull();
  });
});

describe('Laser panel look: overrides, frame, placement and options', () => {
  const frame = () => screen.getByTestId('frame-button');
  const isDefaultTone = (el: HTMLElement) =>
    el.className.includes('bg-bb-surface-2') &&
    el.className.includes('text-bb-text ') &&
    !el.className.includes('bb-error') &&
    !el.className.includes('bb-warning');

  it('frame button: default tone, then amber Confirm Frame with the paused-tone warning', async () => {
    await renderLaser(connectedIdle);
    expect(frame().textContent).toBe('Frame');
    expect(isDefaultTone(frame())).toBe(true);
    expect(frame().querySelector('svg')).not.toBeNull();
    fireEvent.click(frame());
    expect(frame().textContent).toBe('Confirm Frame');
    expect(frame().className).toContain('text-bb-warning');
    expect(frame().className).toContain('rgb(var(--bb-warning)/0.55)');
    const banner = screen.getByTestId('frame-warning');
    expect(banner).toHaveTextContent(/Frame will move laser head around project bounds/);
    expect(banner).toHaveAttribute('role', 'status');
    expect(banner.className).toContain('bg-bb-warning-bg');
  });

  it('frame button: Shift arms it red, Shift-click asks Confirm Laser Frame in red with the alarm-tone warning', async () => {
    await renderLaser(connectedIdle);
    fireEvent.mouseMove(frame(), { shiftKey: true });
    expect(frame().textContent).toBe('Frame: Laser On');
    expect(frame().className).toContain('text-bb-error-fg');
    expect(frame().className).toContain('rgb(var(--bb-error)/0.55)');
    expect(frame().className).not.toMatch(/(^|\s)bg-bb-error(\s|$)/);
    fireEvent.click(frame(), { shiftKey: true });
    expect(frame().textContent).toBe('Confirm Laser Frame');
    expect(frame().className).toContain('text-bb-error-fg');
    const banner = screen.getByTestId('frame-warning');
    expect(banner).toHaveTextContent(/Laser-on frame will fire at low power/);
    expect(banner).toHaveAttribute('role', 'alert');
    expect(banner.className).toContain('bg-bb-error-bg');
    fireEvent.click(frame());
    await act(async () => {});
    expect(machineService.frameJob).toHaveBeenCalledWith('rectangular', undefined, true, 1000);
  });

  it('frame button: the laser-on toggle arms it red too, and its warning is a tooltip', async () => {
    await renderLaser(connectedIdle);
    const toggle = screen.getByTestId('laser-frame-toggle') as HTMLInputElement;
    act(() => toggle.focus());
    expect(screen.getByRole('tooltip')).toHaveTextContent(/Laser-on frame will fire at low power/);
    expect(toggle).toHaveAccessibleDescription(/Laser-on frame will fire at low power/);
    const label = screen.getByText('Frame: Laser On', { selector: 'span' });
    expect(label.closest('label')!.className).not.toContain('text-bb-error-fg');
    fireEvent.click(toggle);
    expect(toggle.checked).toBe(true);
    expect(label.closest('label')!.className).toContain('text-bb-error-fg');
    expect(frame().textContent).toBe('Frame: Laser On');
    expect(frame().className).toContain('text-bb-error-fg');
  });

  it('frame button: the confirm resets to Frame after 3 seconds', async () => {
    vi.useFakeTimers();
    try {
      await renderLaser(connectedIdle);
      fireEvent.click(frame());
      expect(frame().textContent).toBe('Confirm Frame');
      act(() => vi.advanceTimersByTime(3000));
      expect(frame().textContent).toBe('Frame');
      expect(isDefaultTone(frame())).toBe(true);
    } finally {
      vi.useRealTimers();
    }
  });

  it('frame button: Finish Framing keeps the test id and the default tone', async () => {
    await renderLaser(() => {
      running();
      useMachineStore.setState({
        jobProgress: makeJobProgress({ state: 'running', continuous_frame: { id: 'f1', finishing: false } }),
      });
    });
    expect(frame().textContent).toBe('Finish Framing');
    expect(isDefaultTone(frame())).toBe(true);
    fireEvent.click(frame());
    expect(machineService.finishFraming).toHaveBeenCalledWith('f1');
  });

  const overridesAt = () => {
    running();
    useMachineStore.setState({
      machineStatus: makeMachineStatus({ run_state: 'run', feed_override: 120, spindle_override: 90 }),
    });
  };

  it('overrides: Reset all in the heading row, and the middle buttons show the percentage in tint and reset to 100%', async () => {
    await renderLaser(overridesAt);
    const resetAll = button('Reset All Overrides');
    expect(resetAll.className).toContain('bg-transparent');
    const feedReset = within(screen.getByRole('group', { name: 'Feed' })).getByRole('button', { name: /120%/ });
    const powerReset = within(screen.getByRole('group', { name: 'Power' })).getByRole('button', { name: /90%/ });
    expect(feedReset).toHaveAccessibleName('120% Reset to 100%');
    expect(powerReset).toHaveAccessibleName('90% Reset to 100%');
    expect(feedReset.textContent).toBe('120%');
    expect(powerReset.textContent).toBe('90%');
    expect(feedReset.className).toContain('text-bb-accent');
    expect(feedReset.className).toContain('!h-6');
    act(() => feedReset.focus());
    expect(screen.getByRole('tooltip')).toHaveTextContent('Reset to 100%');
    fireEvent.click(resetAll);
    await act(async () => {});
    expect(machineService.resetAllOverrides).toHaveBeenCalled();
    expect(within(screen.getByRole('group', { name: 'Feed' })).getAllByRole('button').map((b) => b.textContent))
      .toEqual(['-10%', '-1%', '120%', '+1%', '+10%']);
  });

  it.each([
    ['Feed', 0, 'setFeedOverride', 'decrease_10'],
    ['Feed', 1, 'setFeedOverride', 'decrease_1'],
    ['Feed', 2, 'setFeedOverride', 'reset'],
    ['Feed', 3, 'setFeedOverride', 'increase_1'],
    ['Feed', 4, 'setFeedOverride', 'increase_10'],
    ['Power', 0, 'setSpindleOverride', 'decrease_10'],
    ['Power', 1, 'setSpindleOverride', 'decrease_1'],
    ['Power', 2, 'setSpindleOverride', 'reset'],
    ['Power', 3, 'setSpindleOverride', 'increase_1'],
    ['Power', 4, 'setSpindleOverride', 'increase_10'],
  ] as const)('overrides: %s button %i sends %s(%s)', async (row, index, method, action) => {
    await renderLaser(overridesAt);
    fireEvent.click(within(screen.getByRole('group', { name: row })).getAllByRole('button')[index]);
    await act(async () => {});
    expect(machineService[method]).toHaveBeenCalledTimes(1);
    expect(machineService[method]).toHaveBeenCalledWith(action);
    const other = method === 'setFeedOverride' ? 'setSpindleOverride' : 'setFeedOverride';
    expect(machineService[other]).not.toHaveBeenCalled();
  });

  it('placement: profile select explains why it is locked while connected, and can be chosen when disconnected', async () => {
    const setActiveProfile = vi.fn().mockResolvedValue(undefined);
    await renderLaser(connectedIdle);
    const row = screen.getByTestId('devices-row');
    fireEvent.focus(row);
    expect(screen.getByRole('tooltip')).toHaveTextContent('Disconnect before switching machine profile');
    fireEvent.blur(row);
    cleanup();
    await renderLaser(() => {
      disconnected();
      useMachineStore.setState({
        profiles: [makeMachineProfile(), makeMachineProfile({ id: 'p2', name: 'Second' })],
        setActiveProfile,
      });
    });
    expect(screen.queryByText('Disconnect before switching machine profile')).toBeNull();
    await chooseOptionByValue('Machine profile', 'p2');
    expect(setActiveProfile).toHaveBeenCalledWith('p2');
  });

  it('placement: Set here is a tint button, Positioning help quiet, status block a flat inset', async () => {
    await renderLaser(connectedIdle);
    const status = screen.getByTestId('start-from-status');
    expect(status.className).toContain('bg-bb-track');
    expect(status.className).not.toMatch(/(^|\s)border(\s|-)/);
    expect(within(status).getByRole('button', { name: 'Set here' }).className).toContain('text-bb-accent');
    expect(within(status).getByRole('button', { name: 'Positioning help' }).className).toContain('bg-transparent');
    expect(screen.getByTestId('devices-button').className).toContain('bg-transparent');
  });

  it('placement: Absolute Coords keeps one explanation and hides the unused picker', async () => {
    const setJobOrigin = vi.fn().mockResolvedValue(undefined);
    await renderLaser(() => {
      connectedIdle();
      useProjectStore.setState({
        project: makeProject({ start_from: 'absolute_coords', job_origin: 'center' }),
        setJobOrigin,
      });
    });
    expect(screen.getByTestId('start-from-status')).toHaveTextContent('Job Origin has no effect.');
    expect(screen.getByRole('button', { name: 'Positioning help' })).toBeEnabled();
    expect(screen.queryByRole('radiogroup', { name: 'Job Origin' })).toBeNull();
    expect(setJobOrigin).not.toHaveBeenCalled();
  });

  it('placement: choosing an anchor saves it', async () => {
    const setJobOrigin = vi.fn().mockResolvedValue(undefined);
    await renderLaser(() => {
      connectedIdle();
      useProjectStore.setState({ setJobOrigin });
    });
    expect(screen.queryByText('Job Origin is ignored in Absolute Coords')).toBeNull();
    fireEvent.click(screen.getByRole('radio', { name: 'Bottom right' }));
    expect(setJobOrigin).toHaveBeenCalledWith('bottom_right');
  });

  it('options: Show Last Position is a switch that reports its state; Optimization and Save GCode carry icons', async () => {
    await renderLaser(connectedIdle);
    const sw = screen.getByTestId('show-last-position-button');
    expect(sw).toHaveAttribute('aria-pressed', 'false');
    fireEvent.click(sw);
    expect(sw).toHaveAttribute('aria-pressed', 'true');
    expect(useUiStore.getState().showLastPosition).toBe(true);
    expect(screen.getByTestId('optimization-settings-button').querySelector('svg')).not.toBeNull();
    expect(screen.getByTestId('save-gcode-button').querySelector('svg')).not.toBeNull();
    expect(screen.getByTestId('save-gcode-button').textContent).toBe('Save GCode');
  });

  it('section order: Frame, then Placement, then Options; Overrides sits after the job controls', async () => {
    await renderLaser(connectedIdle);
    const frameHeading = screen.getByRole('heading', { name: 'Frame' });
    const placement = screen.getByRole('heading', { name: 'Placement' });
    const options = screen.getByRole('heading', { name: 'Options' });
    expect(frameHeading.compareDocumentPosition(placement) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(placement.compareDocumentPosition(options) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    cleanup();
    await renderLaser(running);
    const overrides = screen.getByRole('heading', { name: 'Overrides' });
    expect(screen.getByTestId('job-buttons').compareDocumentPosition(overrides) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(overrides.compareDocumentPosition(screen.getByRole('heading', { name: 'Placement' })) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it('3.9 optimization dialog: shared Select, Toggle and dialog buttons with their test ids, OK saves', async () => {
    await renderLaser(connectedIdle);
    fireEvent.click(screen.getByTestId('optimization-settings-button'));
    const dialog = screen.getByTestId('optimization-modal');
    expect(within(dialog).getByTestId('direction-order-select')).toHaveAttribute('role', 'combobox');
    expect(within(dialog).getByTestId('finish-position-select')).toHaveAttribute('role', 'combobox');
    expect(within(dialog).getByTestId('optimization-enabled')).toHaveAttribute('type', 'checkbox');
    expect(within(dialog).getByTestId('choose-corners')).toBeDisabled();
    fireEvent.click(within(dialog).getByTestId('choose-best-start'));
    expect(within(dialog).getByTestId('choose-corners')).toBeEnabled();
    await chooseOptionByValue('Direction', 'left_right');
    expect(selectedOptionLabel('Direction')).toBe('Left → Right');
    await chooseOptionByValue('Finish position', 'custom_xy');
    expect(within(dialog).getByTestId('finish-x')).toBeInTheDocument();
    fireEvent.click(within(dialog).getByTestId('start-point-checkbox'));
    expect(within(dialog).getByTestId('start-point-x')).toBeInTheDocument();
    expect(within(dialog).getByRole('button', { name: 'OK' }).className).toContain('bg-bb-accent');
    await act(async () => {
      fireEvent.click(within(dialog).getByRole('button', { name: 'OK' }));
    });
    expect(screen.queryByTestId('optimization-modal')).toBeNull();
  });

  it('the connection select block lines up with the sections below it', async () => {
    await renderLaser(connectedIdle);
    expect(screen.getByTestId('laser-connection-block').className).toMatch(/(^|\s)px-3\.5(\s|$)/);
    cleanup();
    await renderLaser(galvoBsl);
    const galvoBlock = screen.getByTestId('laser-connection-block').className;
    expect(galvoBlock).toMatch(/(^|\s)px-3(\s|$)/);
    expect(galvoBlock).not.toMatch(/(^|\s)px-3\.5(\s|$)/);
  });

  it('a galvo laser is offered Trace, frames with it, and falls back to Box on a moving-head laser', async () => {
    const galvoJcz: Fixture = () => {
      connectedIdle();
      useProjectStore.setState({ project: makeProject({ start_from: 'absolute_coords' }) });
      useMachineStore.setState({
        activeProfileId: 'jcz',
        profiles: [makeMachineProfile({
          id: 'jcz',
          firmware_type: 'jcz',
          galvo: { field_width_mm: 110, field_height_mm: 110, sources: [{ id: 'fiber', name: 'Fiber' }] } as never,
        })],
      });
    };
    await renderLaser(galvoJcz);
    const mode = () => within(screen.getByTestId('frame-mode-toggle')).getByRole('radiogroup', { name: 'Frame shape' });
    expect(within(mode()).getAllByRole('radio').map((radio) => radio.textContent)).toEqual(['Box', 'Outline', 'Trace']);
    fireEvent.click(within(mode()).getByRole('radio', { name: 'Trace' }));
    expect(within(mode()).getByRole('radio', { name: 'Trace' })).toHaveAttribute('aria-checked', 'true');
    fireEvent.click(screen.getByTestId('frame-button'));
    fireEvent.click(screen.getByTestId('frame-button'));
    await act(async () => {});
    const frames = vi.mocked(machineService.frameJob).mock.calls;
    expect(frames[frames.length - 1]?.[0]).toBe('contour');

    // The same panel, now on a moving-head profile: no Trace, and Box is chosen.
    await act(async () => {
      useMachineStore.setState({ activeProfileId: 'gantry', profiles: [makeMachineProfile({ id: 'gantry' })] });
    });
    expect(within(mode()).queryByRole('radio', { name: 'Trace' })).toBeNull();
    expect(within(mode()).getByRole('radio', { name: 'Box' })).toHaveAttribute('aria-checked', 'true');
  });

  it('a continuous galvo frame keeps its shape choice and shows why it could not follow the artwork', async () => {
    const framing = (driver: 'jcz_galvo' | 'grbl'): Fixture => () => {
      connectedIdle();
      useProjectStore.setState({ project: makeProject({ start_from: 'absolute_coords' }) });
      useMachineStore.setState({
        controllerSelection: { mode: 'known_driver', driver },
        activeProfileId: 'laser',
        profiles: [makeMachineProfile({
          id: 'laser',
          ...(driver === 'jcz_galvo' ? {
            firmware_type: 'jcz',
            galvo: { field_width_mm: 110, field_height_mm: 110, sources: [{ id: 'fiber', name: 'Fiber' }] } as never,
          } : {}),
        })],
        jobProgress: makeJobProgress({ state: 'running', continuous_frame: { id: 'f1', finishing: false } }),
        frameNotice: 'Outside the field',
      });
    };
    await renderLaser(framing('jcz_galvo'));
    expect(screen.getByRole('button', { name: 'Finish Framing' })).toBeTruthy();
    const mode = within(screen.getByTestId('frame-mode-toggle')).getByRole('radiogroup', { name: 'Frame shape' });
    fireEvent.click(within(mode).getByRole('radio', { name: 'Outline' }));
    expect(useMachineStore.getState().frameMode).toBe('rubber_band');
    expect(screen.getByRole('alert').textContent).toBe('Outside the field');
    cleanup();

    // A moving head finishes the lap it is on: nothing to choose meanwhile.
    await renderLaser(framing('grbl'));
    expect(screen.getByRole('button', { name: 'Finish Framing' })).toBeTruthy();
    expect(screen.queryByTestId('frame-mode-toggle')).toBeNull();
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('galvoBsl: lift buttons keep their names, Frame has the default tone like the gantry Frame, no native titles', async () => {
    await renderLaser(galvoBsl);
    const focus = screen.getByRole('region', { name: 'Focus' });
    for (const name of ['Read lift position', 'Raise the lift', 'Lower the lift']) {
      expect(within(focus).getByRole('button', { name })).not.toHaveAttribute('title');
    }
    const frameCard = screen.getByRole('region', { name: 'Frame' });
    const bslFrame = within(frameCard).getByRole('button', { name: 'Frame' });
    expect(bslFrame.className).toContain('bg-bb-surface-2');
    expect(bslFrame.className).not.toMatch(/(^|\s)bg-bb-accent(\s|$)/);
    const bslShape = within(within(frameCard).getByTestId('bsl-frame-mode-toggle')).getByRole('radiogroup', { name: 'Frame shape' });
    expect(within(bslShape).getAllByRole('radio').map((radio) => radio.textContent)).toEqual(['Box', 'Outline', 'Trace']);
    expect(within(bslShape).getByRole('radio', { name: 'Box' })).toHaveAttribute('aria-checked', 'true');
    for (const radio of within(bslShape).getAllByRole('radio')) expect(radio).not.toHaveAttribute('title');
    const autofocus = within(focus).getByRole('button', { name: 'Autofocus' });
    expect(autofocus.className).toContain('bg-bb-accent/[0.14]');
    expect(autofocus.className).not.toMatch(/(^|\s)bg-bb-accent(\s|$)/);
    expect(within(frameCard).queryByRole('button', { name: 'Check job' })).toBeNull();
    const job = screen.getByRole('region', { name: 'Job' });
    expect(within(job).getByTestId('start-button').previousElementSibling).toBe(button('Check job'));
    expect(within(job).queryByTestId('production-run')).toBeNull();
    const options = screen.getByRole('region', { name: 'Options' });
    expect(within(options).getByRole('switch', { name: 'Count parts' })).toBeEnabled();
    expect(screen.queryByRole('region', { name: 'Service tools' })).toBeNull();
  });

  it('remoteHost with a host snapshot: every host control, and the host state row shows an alarm', async () => {
    const profile = makeMachineProfile();
    await renderLaser(() => {
      remoteHost();
      useRemoteHostStore.setState({
        configured: true,
        online: true,
        url: 'http://host:5900',
        snapshot: {
          protocol_version: 1, boot_id: 'b', owned: true, transfer_id: 't1', consumed: false, busy: false,
          project_name: 'Host copy', machine: { session_state: 'alarm' } as never, progress: null,
          profiles: [profile], active_profile_id: profile.id,
        },
      });
    });
    const panel = screen.getByTestId('remote-host-panel');
    const stateRow = within(panel).getByTestId('remote-connection-state');
    expect(within(stateRow).getByText('Alarm').className).toContain(STATE_TONE_TEXT_CLASS.alarm);
    const stop = within(panel).getByRole('button', { name: 'Stop host laser' });
    expect(stateRow.compareDocumentPosition(stop) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(stop.className).toContain('bg-bb-error');
    for (const name of [
      'Connection settings', 'Connect to host', 'Refresh ports', 'Connect host laser', 'Home host laser',
      'Unlock host laser', 'Transfer and check project', 'Refresh host review', 'Frame on host (laser off)',
      'Start on host', 'Pause on host', 'Resume on host', 'Release host controls',
    ]) {
      expect(within(panel).getByRole('button', { name }), name).toBeInTheDocument();
    }
    for (const name of ['Host machine profile', 'Host USB port', 'Start From', 'Job Origin']) {
      expect(within(panel).getByRole('combobox', { name }), name).toBeInTheDocument();
    }
    expect(within(panel).getByRole('spinbutton', { name: 'Baud rate' })).toBeInTheDocument();
    expect(within(panel).getAllByRole('checkbox')).toHaveLength(2);
    expect(within(panel).getByRole('button', { name: 'Start on host' }).className).toContain('bg-bb-accent');
  });
});
