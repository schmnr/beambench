/**
 * Move panel parity: every control of the Move panel must survive the Run
 * mode restyle with its name, test id and gates. Queries use role and
 * accessible name, label or test id only, never DOM position or classes, so
 * the panel can be regrouped without touching this file.
 */
import '@testing-library/jest-dom/vitest';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { MovePanel } from '../MovePanel';
import { STATE_TONE_DOT_CLASS } from '../stateColors';
import { useMachineStore } from '../../../stores/machineStore';
import { useProjectStore } from '../../../stores/projectStore';
import { useUiStore } from '../../../stores/uiStore';
import { useAppStore } from '../../../stores/appStore';
import { machineService } from '../../../services/machineService';
import type { SavedPosition } from '../../../types/commands';
import type { DeviceCapabilities } from '../../../types/machine';
import type { ProjectOptimization } from '../../../types/project';
import {
  makeAppSettings,
  makeJobProgress,
  makeMachineProfile,
  makeMachineStatus,
  makeProject,
} from '../../../test-utils/projectFixtures';

vi.mock('../../../services/machineService', () => ({
  machineService: {
    getMachineProfiles: vi.fn().mockResolvedValue([]),
    getMachineStatus: vi.fn().mockResolvedValue(undefined),
    getMachineCoordinatesValid: vi.fn().mockResolvedValue(false),
    getSessionState: vi.fn().mockResolvedValue('ready'),
    home: vi.fn().mockResolvedValue(undefined),
    unlock: vi.fn().mockResolvedValue(undefined),
    getSavedPositions: vi.fn().mockResolvedValue([]),
    savePosition: vi.fn().mockResolvedValue([]),
    deleteSavedPosition: vi.fn().mockResolvedValue([]),
    moveLaserTo: vi.fn().mockResolvedValue(undefined),
    moveLaserToProjectPoint: vi.fn().mockResolvedValue(undefined),
    returnToHomedXY: vi.fn().mockResolvedValue(undefined),
    jog: vi.fn().mockResolvedValue(undefined),
    jogCancel: vi.fn().mockResolvedValue(undefined),
    resetWorkOrigin: vi.fn().mockResolvedValue(undefined),
    laserFireStart: vi.fn(),
    laserFireKeepalive: vi.fn().mockResolvedValue(undefined),
    laserFireStop: vi.fn().mockResolvedValue(undefined),
  },
}));

vi.mock('../OverrideControls', () => ({
  OverrideControls: () => <div data-testid="override-controls">Override Controls</div>,
}));

vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn().mockReturnValue(new Promise(() => {})),
}));

const initialMachineState = useMachineStore.getState();
const initialProjectState = useProjectStore.getState();
const initialUiState = useUiStore.getState();
const initialAppState = useAppStore.getState();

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

const SAVED_POSITIONS: SavedPosition[] = Array.from({ length: 5 }, (_, index) => ({
  id: `pos-${index + 1}`,
  name: `Spot ${index + 1}`,
  x: 10 * (index + 1),
  y: 5 * (index + 1),
  z: null,
}));

type Fixture = () => void;

/** A GRBL laser, connected and idle, with an open project, a selection and saved positions. */
const connectedIdle: Fixture = () => {
  useMachineStore.setState({
    sessionState: 'ready',
    machineStatus: makeMachineStatus({ run_state: 'idle', work_position: { x: 12, y: 34, z: 0 } }),
    machineCoordinatesValid: false,
    capabilities: GRBL_CAPABILITIES,
    profiles: [makeMachineProfile()],
    activeProfileId: 'profile-1',
  });
  useProjectStore.setState({
    project: makeProject({ user_origin: [10, 20] }),
    selectedObjectIds: ['obj-1'],
  });
  vi.mocked(machineService.getSavedPositions).mockResolvedValue(SAVED_POSITIONS);
};

const disconnected: Fixture = () => {
  useMachineStore.setState({
    sessionState: 'disconnected',
    machineStatus: null,
    capabilities: null,
    profiles: [makeMachineProfile()],
    activeProfileId: 'profile-1',
  });
};

const alarm: Fixture = () => {
  connectedIdle();
  useMachineStore.setState({
    sessionState: 'alarm',
    machineStatus: makeMachineStatus({ run_state: 'alarm', work_position: { x: 12, y: 34, z: 0 } }),
  });
};

const withZ: Fixture = () => {
  connectedIdle();
  useMachineStore.setState({
    machineStatus: makeMachineStatus({ run_state: 'idle', work_position: { x: 12, y: 34, z: 7 } }),
    profiles: [makeMachineProfile({ supports_z_moves: true })],
  });
};

const ruidaTableAxis: Fixture = () => {
  connectedIdle();
  useMachineStore.setState({
    profiles: [makeMachineProfile({ firmware_type: 'ruida', ruida_table_axis: 'u' })],
  });
};

const rotary: Fixture = () => {
  connectedIdle();
  useMachineStore.setState({
    profiles: [makeMachineProfile({ supports_z_moves: true, rotary_enabled: true })],
  });
};

const jobRunning: Fixture = () => {
  connectedIdle();
  useMachineStore.setState({
    sessionState: 'running',
    machineStatus: makeMachineStatus({ run_state: 'run', work_position: { x: 12, y: 34, z: 0 } }),
    jobProgress: makeJobProgress({ state: 'running' }),
  });
};

const fireEnabled: Fixture = () => {
  connectedIdle();
  useMachineStore.setState({
    profiles: [makeMachineProfile({ enable_laser_fire_button: true, default_fire_power_percent: 3 })],
  });
};

const jogging: Fixture = () => {
  connectedIdle();
  useMachineStore.setState({
    machineStatus: makeMachineStatus({ run_state: 'jog', work_position: { x: 12, y: 34, z: 0 } }),
  });
};

const held: Fixture = () => {
  connectedIdle();
  useMachineStore.setState({
    machineStatus: makeMachineStatus({ run_state: 'hold', work_position: { x: 12, y: 34, z: 0 } }),
  });
};

async function renderMove(fixture: Fixture) {
  fixture();
  const result = render(<MovePanel />);
  await waitFor(() => expect(machineService.getSavedPositions).toHaveBeenCalled());
  return result;
}

function savedToggle() {
  return screen.getByRole('button', { name: /^Saved positions \(\d+\)$/ });
}

function button(name: string | RegExp) {
  return screen.getByRole('button', { name }) as HTMLButtonElement;
}

beforeEach(() => {
  useMachineStore.setState({ loadProfiles: vi.fn().mockResolvedValue(undefined) });
});

afterEach(() => {
  cleanup();
  localStorage.clear();
  vi.clearAllMocks();
  vi.mocked(machineService.getSavedPositions).mockResolvedValue([]);
  useMachineStore.setState(initialMachineState, true);
  useProjectStore.setState(initialProjectState, true);
  useUiStore.setState(initialUiState, true);
  useAppStore.setState(initialAppState, true);
});

describe('Move panel parity: connected and idle', () => {
  it('2.1 status row: run state, Get Position, Home and Unlock', async () => {
    await renderMove(connectedIdle);
    expect(within(screen.getByTestId('move-machine-state')).getByText('Idle')).toBeInTheDocument();
    expect(button('Get Position').disabled).toBe(false);
    expect(button('Home').disabled).toBe(false);
    expect(button('Unlock').disabled).toBe(true);
  });

  it('2.2 idle readout, one homing note and the DEV preview toggle', async () => {
    await renderMove(connectedIdle);
    const readout = screen.getByLabelText('Current: X 12, Y 34 mm');
    expect(within(readout).getByText('12.00')).toBeInTheDocument();
    expect(within(readout).getByText('34.00')).toBeInTheDocument();
    expect(within(readout).queryByText('Z')).toBeNull();
    expect(screen.getByText(/Position not homed/).getAttribute('role')).toBe('status');
    expect(screen.queryByTestId('move-status-telemetry')).toBeNull();
    expect(screen.getByRole('checkbox', { name: /Preview connected UI/ })).toBeInTheDocument();
  });

  it('2.2b telemetry line can wrap between pairs at panel width, values never break', async () => {
    await renderMove(() => {
      connectedIdle();
      useMachineStore.setState({ sessionState: 'running', machineStatus: makeMachineStatus({
        run_state: 'run', feed_rate: 1200, spindle_speed: 400, feed_override: 90,
      }) });
    });
    const telemetry = screen.getByTestId('move-status-telemetry');
    expect(telemetry).toHaveTextContent('90%');
    expect(telemetry.className).toContain('flex-wrap');
    expect(telemetry.className).not.toContain('whitespace-nowrap');
    const values = telemetry.querySelectorAll('b');
    expect(values.length).toBe(3);
    for (const value of values) expect(value.className).toContain('whitespace-nowrap');
  });

  it('keeps changed overrides and nonzero laser readings visible while idle', async () => {
    await renderMove(() => {
      connectedIdle();
      useMachineStore.setState({ machineStatus: makeMachineStatus({ rapid_override: 50 }) });
    });
    expect(screen.getByTestId('move-status-telemetry')).toHaveTextContent('50%');
    act(() => useMachineStore.setState({ machineStatus: makeMachineStatus({ spindle_speed: 400 }) }));
    expect(screen.getByTestId('move-status-telemetry')).toHaveTextContent('Laser S: 400');
    expect(screen.getByTestId('move-status-telemetry')).not.toHaveTextContent('Overrides:');
  });

  it('2.3 feed rate input', async () => {
    useUiStore.setState({ moveWindowJogFeedRateMmMin: 600 });
    await renderMove(connectedIdle);
    expect((screen.getByRole('spinbutton', { name: 'Feed (mm/min)' }) as HTMLInputElement).value).toBe('600');
  });

  it('2.4 go to position', async () => {
    await renderMove(connectedIdle);
    expect(screen.getByRole('heading', { name: 'Go to position' })).toBeInTheDocument();
    expect(screen.getByTestId('goto-button').closest('[data-bottom-section="goto"]')).not.toBeNull();
    expect(screen.getByLabelText('X (mm)')).toBeInTheDocument();
    expect(screen.getByLabelText('Y (mm)')).toBeInTheDocument();
    expect(screen.queryByLabelText('Z (mm)')).toBeNull();
    expect((screen.getByTestId('goto-button') as HTMLButtonElement).disabled).toBe(false);
    expect((screen.getByTestId('goto-machine-zero-button') as HTMLButtonElement).disabled).toBe(true);
    expect(button('Use Current').disabled).toBe(false);
    expect(screen.queryByText('Home the machine first to return to homed XY.')).toBeNull();
  });

  it('2.4 Return to Homed XY explains itself by tooltip when enabled', async () => {
    await renderMove(() => {
      connectedIdle();
      useMachineStore.setState({ machineCoordinatesValid: true });
    });
    const back = screen.getByTestId('goto-machine-zero-button') as HTMLButtonElement;
    expect(back.disabled).toBe(false);
    expect(screen.queryByText('Home the machine first to return to homed XY.')).toBeNull();
    fireEvent.focus(back);
    expect(screen.getByRole('tooltip').textContent).toBe(
      'Returns X/Y to the position reported after homing. Leaves Z unchanged.',
    );
  });

  it('2.5 jog step sizes and the hold hint', async () => {
    await renderMove(connectedIdle);
    expect(screen.getByText('Step Size (mm)')).toBeInTheDocument();
    const steps = screen.getByRole('radiogroup', { name: 'Step Size (mm)' });
    for (const size of ['0.1', '1', '10', '100']) {
      expect(within(steps).getByRole('radio', { name: size })).toBeInTheDocument();
    }
    expect(screen.queryByText(/Select ∞/)).toBeNull();
    expect(screen.queryByText('Hold an arrow to jog')).toBeNull();
    fireEvent.click(within(steps).getByRole('radio', { name: 'Continuous jog' }));
    expect(screen.getByText('Hold an arrow to jog')).toBeInTheDocument();
    fireEvent.focus(within(steps).getByRole('radio', { name: 'Continuous jog' }));
    expect(screen.getByRole('tooltip')).toHaveTextContent('Select ∞ and hold an arrow to jog continuously.');
    expect(screen.queryByTestId('auxiliary-axis-jog-positive')).toBeNull();
    expect(screen.queryByTestId('stop-jog-button')).toBeNull();
  });

  it('2.5 eight jog directions by role and name', async () => {
    await renderMove(connectedIdle);
    for (const name of [
      'Jog Northwest', 'Jog Up', 'Jog Northeast', 'Jog Left',
      'Jog Right', 'Jog Southwest', 'Jog Down', 'Jog Southeast',
    ]) {
      expect(button(name).disabled).toBe(false);
    }
  });

  it('2.5 jog directions are disabled during a job', async () => {
    await renderMove(jobRunning);
    expect(button('Jog Up').disabled).toBe(true);
    expect(button('Jog Southeast').disabled).toBe(true);
  });

  it('2.6 saved positions: save, manage, four rows and the overflow count', async () => {
    await renderMove(connectedIdle);
    expect(await screen.findByText('Spot 1 (10, 5)')).toBeInTheDocument();
    expect(savedToggle().getAttribute('aria-expanded')).toBe('true');
    expect(savedToggle().textContent).toContain('(5)');
    expect(savedToggle().closest('[data-bottom-section="saved"]')).not.toBeNull();
    expect(button('+ Save Current').disabled).toBe(false);
    expect(button('Manage').disabled).toBe(false);
    expect(screen.queryByText('Spot 5 (50, 25)')).toBeNull();
    expect(screen.getByText('+1 more')).toBeInTheDocument();
    // The main Go keeps the plain name; each row Go names its position.
    expect(screen.getAllByRole('button', { name: 'Go' })).toHaveLength(1);
    for (const name of ['Spot 1', 'Spot 2', 'Spot 3', 'Spot 4']) {
      expect(button(`Go ${name}`).disabled).toBe(false);
    }
    expect(screen.queryByRole('button', { name: 'Go Spot 5' })).toBeNull();
  });

  it('2.11 inline Save Position and Manage Positions inside Saved positions', async () => {
    await renderMove(connectedIdle);
    await screen.findByText('Spot 1 (10, 5)');
    fireEvent.click(button('+ Save Current'));
    expect(screen.getByText('Save Position')).toBeInTheDocument();
    const name = screen.getByRole('textbox', { name: 'Position name' });
    expect(name.getAttribute('placeholder')).toBe('Position name');
    expect(name.closest('[data-bottom-section="saved"]')).not.toBeNull();
    expect(button('Save')).toBeInTheDocument();
    fireEvent.click(button('Manage'));
    expect(screen.getByText('Manage Positions')).toBeInTheDocument();
    expect(screen.getAllByRole('button', { name: 'Delete position' })).toHaveLength(5);
    expect(screen.getAllByRole('button', { name: 'Close' })).toHaveLength(2);
  });

  it('2.7 origin and finish', async () => {
    await renderMove(connectedIdle);
    expect(screen.getByRole('heading', { name: 'Origin and finish' })).toBeInTheDocument();
    expect(button('Set Origin').closest('[data-bottom-section="origin"]')).not.toBeNull();
    expect(button('Set Origin').disabled).toBe(false);
    expect(button('Clear Origin').disabled).toBe(false);
    expect(button('Go Origin').disabled).toBe(false);
    expect(button('Set Finish').disabled).toBe(false);
    for (const state of ['running', 'paused'] as const) {
      act(() => useMachineStore.setState({ sessionState: state }));
      for (const name of ['Set Finish', 'Clear Origin', 'Go Origin', 'Set Origin']) {
        expect(button(name)).toBeDisabled();
      }
    }
  });

  it('2.7 shows where the origin is, and offers Clear and Go only when there is one', async () => {
    await renderMove(connectedIdle);
    const origin = within(screen.getByRole('group', { name: 'Origin' }));
    expect(origin.getByText('10, 20')).toBeInTheDocument();
    act(() => button('Clear Origin').focus());
    fireEvent.click(button('Clear Origin'));
    await waitFor(() => expect(origin.getByText('Not set')).toBeInTheDocument());
    expect(screen.queryByRole('button', { name: 'Clear Origin' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Go Origin' })).toBeNull();
    // The button that had the focus is gone, so the focus stays in the row.
    await waitFor(() => expect(button('Set Origin')).toHaveFocus());
  });

  it('2.7 says where the laser will finish', async () => {
    await renderMove(connectedIdle);
    const finish = within(screen.getByRole('group', { name: 'Finish' }));
    const set = (optimization: Partial<ProjectOptimization>) => act(() => {
      const project = useProjectStore.getState().project!;
      useProjectStore.setState({ project: { ...project, optimization: { ...project.optimization, ...optimization } } });
    });
    set({ finish_position: 'origin' });
    expect(finish.getByText('Return to origin')).toBeInTheDocument();
    set({ finish_position: 'dont_move' });
    expect(finish.getByText("Don't move")).toBeInTheDocument();
    set({ finish_position: 'custom_xy', finish_x: 12.5, finish_y: 254 });
    expect(finish.getByText('12.5, 254')).toBeInTheDocument();
    act(() => useAppStore.setState({ settings: makeAppSettings({ display_unit: 'inches' }) }));
    expect(finish.getByText('0.4921, 10')).toBeInTheDocument();
  });

  it('2.8 laser to selection', async () => {
    await renderMove(connectedIdle);
    expect(button('Laser to Selection').disabled).toBe(false);
    expect(button('Laser to Selection').closest('[data-bottom-section="goto"]')).not.toBeNull();
    expect(screen.queryByText('Open a project to use selection, origin, and finish controls.')).toBeNull();
  });

  it('2.9 Fire is hidden unless the profile enables it', async () => {
    await renderMove(connectedIdle);
    expect(screen.queryByRole('button', { name: 'Hold to Fire' })).toBeNull();
  });
});

describe('Move panel parity: machine variants', () => {
  it('disconnected: banner, run state word, Home disabled, project hint and empty saved list', async () => {
    await renderMove(disconnected);
    const banner = screen.getByTestId('move-banner-disconnected');
    expect(banner.getAttribute('role')).toBe('status');
    expect(banner.textContent).toContain('No laser connected.');
    expect(banner.textContent).toContain('Open Devices to connect.');
    expect(within(screen.getByTestId('move-machine-state')).getByText('Machine disconnected')).toBeInTheDocument();
    expect(button('Home').disabled).toBe(true);
    expect(button('Unlock').disabled).toBe(true);
    expect(button('Get Position').disabled).toBe(true);
    expect(screen.queryByRole('alert')).toBeNull();
    expect(screen.queryByTestId('move-status-telemetry')).toBeNull();
    // Nothing saved: the section starts collapsed and opens to the empty text.
    expect(savedToggle().getAttribute('aria-expanded')).toBe('false');
    expect(screen.queryByText('No saved positions')).toBeNull();
    fireEvent.click(savedToggle());
    expect(screen.getByText('No saved positions')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Manage' })).toBeNull();
    expect(button('+ Save Current').disabled).toBe(true);
    expect((screen.getByTestId('goto-button') as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByText('Open a project to use selection, origin, and finish controls.')).toBeInTheDocument();
  });

  it('connecting: no disconnected banner', async () => {
    await renderMove(() => {
      disconnected();
      useMachineStore.setState({ sessionState: 'connecting' });
    });
    expect(screen.queryByTestId('move-banner-disconnected')).toBeNull();
  });

  it('alarm: one alert with the homing hint, Unlock enabled and outlined red', async () => {
    await renderMove(alarm);
    const alert = screen.getByRole('alert');
    expect(alert.textContent).toContain('Alarm.');
    expect(alert.textContent).toContain('Unlock, then home the machine.');
    expect(screen.queryByTestId('move-banner-disconnected')).toBeNull();
    const unlock = button('Unlock');
    expect(unlock.disabled).toBe(false);
    expect(unlock.className).toContain('text-bb-error-fg');
    expect(button('Home').disabled).toBe(false);
  });

  it('alarm without homing: the hint asks only for Unlock', async () => {
    await renderMove(() => {
      alarm();
      useMachineStore.setState({ capabilities: { ...GRBL_CAPABILITIES, can_home: false } });
    });
    expect(screen.getByRole('alert').textContent).toContain('Unlock to continue.');
  });

  it('alarm with rotary: the hint asks only for Unlock', async () => {
    await renderMove(() => {
      alarm();
      useMachineStore.setState({ profiles: [makeMachineProfile({ rotary_enabled: true })] });
    });
    expect(screen.getByRole('alert').textContent).toContain('Unlock to continue.');
  });

  it('hold: the run state word is Hold with the paused tone', async () => {
    await renderMove(held);
    const state = screen.getByTestId('move-machine-state');
    expect(within(state).getByText('Hold')).toBeInTheDocument();
    const dot = within(state).getByTestId('move-machine-state-dot');
    for (const cls of STATE_TONE_DOT_CLASS.paused.split(' ')) {
      expect(dot.className).toContain(cls);
    }
  });

  it('withZ: Z readout cell, Z go-to field and Z jog buttons', async () => {
    await renderMove(withZ);
    const readout = screen.getByLabelText('Current: X 12, Y 34, Z 7 mm');
    expect(within(readout).getByText('Z')).toBeInTheDocument();
    expect(within(readout).getByText('7.00')).toBeInTheDocument();
    expect(screen.getByLabelText('Z (mm)')).toBeInTheDocument();
    expect(screen.getByTestId('auxiliary-axis-jog-negative')).toBeInTheDocument();
    expect(screen.getByTestId('auxiliary-axis-jog-positive')).toBeInTheDocument();
  });

  it('ruidaTableAxis: lift table label and aux jog buttons, no Z readout', async () => {
    await renderMove(ruidaTableAxis);
    expect(screen.getByText('Lift table (U axis)')).toBeInTheDocument();
    expect(screen.getByTestId('auxiliary-axis-jog-negative')).toBeInTheDocument();
    expect(screen.getByTestId('auxiliary-axis-jog-positive')).toBeInTheDocument();
    expect(screen.queryByLabelText('Z (mm)')).toBeNull();
  });

  it('rotary: no manual Z jog, Home disabled, no not-homed note', async () => {
    await renderMove(rotary);
    expect(screen.queryByTestId('auxiliary-axis-jog-positive')).toBeNull();
    expect(button('Home').disabled).toBe(true);
    expect(screen.queryByText(/Position not homed/)).toBeNull();
  });

  it('jobRunning: Overrides are not shown in Move', async () => {
    await renderMove(jobRunning);
    expect(screen.queryByTestId('override-controls')).toBeNull();
    expect(button('Home').disabled).toBe(true);
  });

  it('jogging: Stop Jog is shown', async () => {
    await renderMove(jogging);
    expect(screen.getByTestId('stop-jog-button')).toBeInTheDocument();
  });

  it('fireEnabled: Hold to Fire and its power', async () => {
    await renderMove(fireEnabled);
    expect(button('Hold to Fire').disabled).toBe(false);
    expect(button('Hold to Fire').className).not.toMatch(/red|bb-error/);
    expect(button('Hold to Fire').closest('[data-bottom-section="safety"]')).not.toBeNull();
    expect(screen.getByText('Power: 3%')).toBeInTheDocument();
  });

  it('fireEnabled without manual-fire capability: no Hold to Fire', async () => {
    await renderMove(() => {
      fireEnabled();
      useMachineStore.setState({ capabilities: { ...GRBL_CAPABILITIES, can_manual_fire: false } });
    });
    expect(screen.queryByRole('button', { name: 'Hold to Fire' })).toBeNull();
  });

  it('fireEnabled during a job: Hold to Fire is disabled', async () => {
    await renderMove(() => {
      fireEnabled();
      useMachineStore.setState({
        sessionState: 'running',
        machineStatus: makeMachineStatus({ run_state: 'run', work_position: { x: 12, y: 34, z: 0 } }),
        jobProgress: makeJobProgress({ state: 'running' }),
      });
    });
    expect(button('Hold to Fire').disabled).toBe(true);
    expect((await screen.findByRole('button', { name: 'Go Spot 1' }) as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByTestId('goto-button') as HTMLButtonElement).disabled).toBe(true);
  });

  it('bsl: no telemetry line', async () => {
    await renderMove(() => {
      connectedIdle();
      useMachineStore.setState({ runtimeControllerModel: 'bsl' });
    });
    expect(screen.queryByTestId('move-status-telemetry')).toBeNull();
  });
});
