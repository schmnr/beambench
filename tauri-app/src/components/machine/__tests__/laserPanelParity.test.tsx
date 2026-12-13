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
import { G3_TOOLS_OPEN_KEY } from '../G3BoardPanel';
import { STATE_TONE_DOT_CLASS, STATE_TONE_TEXT_CLASS } from '../stateColors';
import { useMachineStore } from '../../../stores/machineStore';
import { usePreviewStore } from '../../../stores/previewStore';
import { useProjectStore } from '../../../stores/projectStore';
import { useUiStore } from '../../../stores/uiStore';
import { useAppStore } from '../../../stores/appStore';
import { useJobRecoveryStore } from '../../../stores/jobRecoveryStore';
import { useRemoteHostStore } from '../../../stores/remoteHostStore';
import { machineService } from '../../../services/machineService';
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
    g3WorkLightConfigured: vi.fn().mockResolvedValue(false),
    setG3WorkLight: vi.fn(),
    checkBslStop: vi.fn(),
    readBslBoardStatus: vi.fn(),
    readBslInputs: vi.fn(),
    readBslAxes: vi.fn(),
    stepBslLift: vi.fn(),
    centerG3Mirrors: vi.fn(),
    g3FocusReference: vi.fn().mockResolvedValue({ height_table: true, sources: ['fiber'] }),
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
export const galvoG3: Fixture = () => {
  connectedIdle();
  vi.mocked(machineService.bslStatusAvailable).mockResolvedValue(true);
  useProjectStore.setState({ project: makeProject({ start_from: 'absolute_coords' }) });
  useMachineStore.setState({
    runtimeControllerModel: 'bsl',
    capabilities: { ...GRBL_CAPABILITIES, can_run_job: true, can_frame: false },
    activeProfileId: 'g3',
    profiles: [makeMachineProfile({
      id: 'g3',
      firmware_type: 'bsl',
      galvo: {
        field_width_mm: 110, field_height_mm: 110,
        g3_z_axis_index: 1, g3_lift_half_mm_pulses: 3200,
        sources: [{ id: 'fiber', name: 'Fiber' }],
      } as never,
    })],
  });
};

/** A G3 whose profile has no lens maps yet: status and Stop only. */
export const g3StatusOnly: Fixture = () => {
  galvoG3();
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
  // G3 cards look up this computer's access on mount; let that settle.
  await act(async () => {
    result = render(<LaserPanel />);
  });
  return result;
}

function button(name: string | RegExp) {
  return screen.getByRole('button', { name }) as HTMLButtonElement;
}

beforeEach(() => {
  localStorage.setItem(G3_TOOLS_OPEN_KEY, '1');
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
    expect(
      screen.getByText('Disconnect the laser from this computer before choosing a remote host.'),
    ).toBeInTheDocument();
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
    expect(screen.getByTestId('frame-mode-toggle')).toHaveTextContent('Box');
    expect(screen.getByTestId('laser-frame-toggle')).not.toBeChecked();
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
    expect(screen.getByTestId('devices-button')).toHaveTextContent('Manage Machine Profiles...');
    const status = screen.getByTestId('start-from-status');
    expect(status).toHaveAttribute('role', 'status');
    expect(within(status).getByText(/Saved at X 10.0, Y 20.0 mm/)).toBeInTheDocument();
    expect(within(status).getByRole('button', { name: 'Set here' })).toBeEnabled();
    expect(within(status).getByRole('button', { name: 'Positioning help' })).toBeInTheDocument();
    expect(screen.getByText('Job Origin')).toBeInTheDocument();
    for (const name of ['TL', 'TC', 'TR', 'CL', 'C', 'CR', 'BL', 'BC', 'BR']) {
      expect(button(name).disabled, name).toBe(false);
    }
    fireEvent.click(screen.getByTestId('devices-button'));
    expect(screen.getByTestId('devices-dialog')).toBeInTheDocument();
  });

  it.todo('3.10 Start From is a select named "Start From" (Task 7)');
  it.todo('3.10 Placement heading groups profile, Start From and Job Origin (Task 7)');
  it.todo('3.7 Frame section heading and Box / Outline segmented control (Task 6)');
  it.todo('3.8 Overrides section heading in the Laser panel (Task 6)');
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
  it('galvoG3: Job heading, Focus, Frame, Light and door, Service tools; gantry-only controls absent', async () => {
    await renderLaser(galvoG3);
    const job = screen.getByRole('region', { name: 'Job' });
    expect(within(job).getByRole('heading', { name: 'Job' })).toBeInTheDocument();
    expect(within(job).getByTestId('start-button')).toBeInTheDocument();
    expect(within(job).getByTestId('stop-button')).toBeInTheDocument();
    expect(screen.getByRole('region', { name: 'Focus' })).toBeInTheDocument();
    expect(screen.getByRole('region', { name: 'Light and door' })).toBeInTheDocument();
    expect(screen.getByRole('region', { name: 'Service tools' })).toBeInTheDocument();
    expect(screen.getByRole('region', { name: 'Options' })).toBeInTheDocument();
    expect(screen.getByRole('region', { name: 'Machine' })).toBeInTheDocument();
    expect(screen.getByTestId('g3-console')).toBeInTheDocument();
    expect(button('Check job')).toBeInTheDocument();
    expect(screen.queryByTestId('show-last-position-button')).toBeNull();
    expect(screen.queryByTestId('save-gcode-button')).toBeNull();
    expect(screen.queryByText('Job Origin')).toBeNull();
    expect(screen.queryByTestId('start-from-status')).toBeNull();
  });

  it('galvoG3 in alarm: the state row is the alarm indication, in the alarm colour', async () => {
    await renderLaser(() => {
      galvoG3();
      useMachineStore.setState({ sessionState: 'alarm', machineStatus: makeMachineStatus({ run_state: 'alarm' }) });
    });
    const label = within(screen.getByTestId('connection-bar')).getByText('Alarm');
    expect(label.className).toContain(STATE_TONE_TEXT_CLASS.alarm);
  });

  it('g3StatusOnly: the note and a lone Stop, no job buttons', async () => {
    await renderLaser(g3StatusOnly);
    expect(screen.getByTestId('g3-status-only')).toHaveAttribute('role', 'note');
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

  it('paused colours the state label amber', async () => {
    await renderLaser(paused);
    const row = screen.getByTestId('connection-bar');
    expect(within(row).getByText('Paused').className).toContain(STATE_TONE_TEXT_CLASS.paused);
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
