import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, render, screen, fireEvent, waitFor, within } from '@testing-library/react';
import { LaserPanel } from '../LaserPanel';
import { BslBoardPanel, BslDeveloperTools, BSL_TOOLS_OPEN_KEY } from '../BslBoardPanel';
import { BslFocusCard } from '../BslFocusCard';
import { useMachineStore } from '../../../stores/machineStore';
import { usePreviewStore } from '../../../stores/previewStore';
import { useProjectStore } from '../../../stores/projectStore';
import { useUiStore } from '../../../stores/uiStore';
import { useNotificationStore } from '../../../stores/notificationStore';
import { useAppStore } from '../../../stores/appStore';
import { useJobRecoveryStore } from '../../../stores/jobRecoveryStore';
import { useAutoStartStore } from '../../../stores/autoStartStore';
import { machineService } from '../../../services/machineService';
import { previewService } from '../../../services/previewService';
import { chooseOptionByValue, selectedOptionLabel } from '../../../test-utils/selectHelpers';
import {
  makeJobProgress,
  makeAppSettings,
  makeMachineProfile,
  makeMachineStatus,
  makeProject,
  makeProjectObject,
} from '../../../test-utils/projectFixtures';

vi.mock('../../../hooks/useMachinePolling', () => ({
  useMachinePolling: vi.fn(),
}));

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
    getMachineProfilePresets: vi.fn().mockResolvedValue([]),
    rehearseBslArtwork: vi.fn(),
    home: vi.fn().mockResolvedValue(undefined),
    unlock: vi.fn().mockResolvedValue(undefined),
    connect: vi.fn().mockResolvedValue(undefined),
    disconnect: vi.fn().mockResolvedValue(undefined),
    sendGcodeLine: vi.fn().mockResolvedValue(undefined),
    frameJob: vi.fn().mockResolvedValue(undefined),
    frameGalvoRotaryCenterline: vi.fn().mockResolvedValue(null),
    galvoFrameCenterCrosshair: vi.fn().mockResolvedValue(null),
    startJob: vi.fn().mockResolvedValue(undefined),
    pauseJob: vi.fn().mockResolvedValue(undefined),
    resumeJob: vi.fn().mockResolvedValue(undefined),
    cancelJob: vi.fn().mockResolvedValue(undefined),
    finishFraming: vi.fn().mockResolvedValue(undefined),
    emergencyStop: vi.fn().mockResolvedValue(undefined),
    getSessionState: vi.fn().mockResolvedValue('ready'),
    setWorkOrigin: vi.fn().mockResolvedValue([10, 20]),
    resetWorkOrigin: vi.fn().mockResolvedValue(undefined),
    runPreflightCheck: vi.fn().mockResolvedValue({ outcome: 'pass', checks: [] }),
    setActiveProfile: vi.fn().mockResolvedValue(undefined),
    selectGalvoLensSlot: vi.fn().mockResolvedValue(undefined),
  },
}));

vi.mock('../../../services/previewService', () => ({
  previewService: {
    exportGcode: vi.fn().mockResolvedValue('ok'),
    generatePreview: vi.fn().mockResolvedValue(null),
    cancelPlanning: vi.fn(),
    getOptimizationSettings: vi
      .fn()
      .mockResolvedValue({ cut_order: 'optimized', travel_optimization: true }),
    updateOptimizationSettings: vi.fn().mockResolvedValue(undefined),
  },
}));

vi.mock('../JobProgressBar', () => ({
  JobProgressBar: () => <div data-testid="job-progress-bar">Job Progress</div>,
}));

vi.mock('../OverrideControls', () => ({
  OverrideControls: () => <div data-testid="override-controls">Override Controls</div>,
}));

vi.mock('../PreflightDialog', () => ({
  PreflightDialog: () => <div data-testid="preflight-dialog">Preflight</div>,
}));

vi.mock('../../dialogs/DeviceSettingsDialog', () => ({
  DeviceSettingsDialog: ({ onClose }: { onClose: () => void }) => (
    <div data-testid="devices-dialog">
      <button onClick={onClose}>Close Devices</button>
    </div>
  ),
}));

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null) }));
vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn().mockReturnValue(new Promise(() => {})),
}));

const initialMachineState = useMachineStore.getState();
const initialPreviewState = usePreviewStore.getState();
const initialProjectState = useProjectStore.getState();
const initialUiState = useUiStore.getState();
const initialNotificationState = useNotificationStore.getState();
const initialAppState = useAppStore.getState();
const initialRecoveryState = useJobRecoveryStore.getState();

// Most panel scenarios exercise a ready GRBL controller.
const grblCapabilities = {
  can_home: true, can_jog: true, can_jog_continuous: true, can_unlock: true,
  can_pause_resume: true, can_set_origin: true, can_frame: true, can_run_job: true,
  reports_absolute_position: true, can_manual_fire: true, can_adjust_overrides: true,
  supports_rotary: false, supports_cylinder: false, supports_camera_alignment: false,
};
const initialAutoStartState = useAutoStartStore.getState();

beforeEach(() => {
  useMachineStore.setState({ capabilities: grblCapabilities });
  // The tool tests work with the Service tools section already open.
  localStorage.setItem(BSL_TOOLS_OPEN_KEY, '1');
});

// A galvo machine profile, for the cards that need one.
const useBslProfile = () => useMachineStore.setState({
  activeProfileId: 'bsl',
  profiles: [makeMachineProfile({
    id: 'bsl', firmware_type: 'bsl',
    galvo: { field_width_mm: 110, field_height_mm: 110, sources: [] } as never,
  })],
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  localStorage.clear();
  vi.mocked(machineService.bslStatusAvailable).mockResolvedValue(false);
  useMachineStore.setState(initialMachineState, true);
  usePreviewStore.setState(initialPreviewState, true);
  useProjectStore.setState(initialProjectState, true);
  useUiStore.setState(initialUiState, true);
  useNotificationStore.setState(initialNotificationState, true);
  useAppStore.setState(initialAppState, true);
  useJobRecoveryStore.setState(initialRecoveryState, true);
  useAutoStartStore.setState(initialAutoStartState, true);
});

const setConnectedWithProject = (artwork = false) => {
  useMachineStore.setState({
    sessionState: 'ready',
    machineStatus: makeMachineStatus({ run_state: 'idle' }),
    profiles: [],
    jobProgress: null,
  });
  useProjectStore.setState({
    project: makeProject({
      ...(artwork ? { objects: [makeProjectObject({id: "star"})] } : { layers: [], objects: [] }),
      start_from: 'absolute_coords',
      job_origin: 'top_left',
    }),
  });
};

describe('LaserPanel', () => {
  it.each(['uv', 'fiber'])('blocks a UV preset saved with a %s source', async kind => {
    if (kind === 'fiber') {
      vi.mocked(machineService.getMachineProfilePresets).mockResolvedValueOnce([
        { id: 'sculpfun_v5_70mm', source_capabilities: { source_kind: 'uv' } } as never,
      ]);
    }
    setConnectedWithProject();
    useMachineStore.setState({
      activeProfileId: 'uv',
      runtimeControllerModel: 'bsl',
      capabilities: { ...grblCapabilities, can_frame: false },
      profiles: [makeMachineProfile({
        id: 'uv', firmware_type: 'bsl', preset_id: 'sculpfun_v5_70mm',
        galvo: { field_width_mm: 70, field_height_mm: 70, sources: [{ id: 'uv', kind }] } as never,
      })],
    });
    render(<LaserPanel />);
    expect(await screen.findByText(/UV framing is disabled/)).toBeTruthy();
    expect(screen.queryByTestId('bsl-frame-mode-toggle')).toBeNull();
    expect(screen.queryByTestId('galvo-crosshair-frame-button')).toBeNull();
    expect(screen.getByTestId('start-button')).toBeTruthy();
  });

  it('groups a connected galvo panel into titled sections and hides gantry-only controls', () => {
    setConnectedWithProject();
    useMachineStore.setState({ runtimeControllerModel: 'bsl', capabilities: { ...grblCapabilities, can_frame: false } });
    useBslProfile();
    render(<LaserPanel />);
    for (const name of ['Machine', 'Job', 'Frame', 'Light and door', 'Options']) {
      const region = screen.getByRole('region', { name });
      expect(within(region).getByRole('heading', { name })).toBeTruthy();
    }
    expect(within(screen.getByRole('region', { name: 'Machine' })).getByTestId('profile-select')).toBeTruthy();
    expect(within(screen.getByRole('region', { name: 'Job' })).getByTestId('start-button')).toBeTruthy();
    expect(screen.queryByTestId('show-last-position-button')).toBeNull();
    expect(screen.queryByTestId('save-gcode-button')).toBeNull();
    expect(screen.queryByTestId('start-from-status')).toBeNull();
    expect(screen.queryByText('Job Origin')).toBeNull();
  });

  it('still offers Start From on a galvo when the project is not set to absolute coordinates', () => {
    setConnectedWithProject();
    useProjectStore.setState({ project: makeProject({ start_from: 'current_position' }) });
    useMachineStore.setState({ runtimeControllerModel: 'bsl', capabilities: null });
    useBslProfile();
    render(<LaserPanel />);
    expect(screen.getByTestId('start-from-status')).toBeTruthy();
    expect(screen.queryByText('Job Origin')).toBeNull();
  });

  it('locks Start From to Current Position while rotary is on and restores the project choice after', () => {
    // Feedback 103: rotary was on and the project used User Origin, so Frame
    // was refused with no way forward in the panel.
    setConnectedWithProject();
    useProjectStore.setState({
      project: makeProject({ start_from: 'user_origin', user_origin: [140, 0] }),
    });
    useMachineStore.setState({
      activeProfileId: 'rotary',
      profiles: [makeMachineProfile({ id: 'rotary', rotary_enabled: true })],
    });
    const { rerender } = render(<LaserPanel />);

    expect(selectedOptionLabel('Start From')).toBe('Current Position');
    expect((screen.getByRole('combobox', { name: 'Start From' }) as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByTestId('start-from-rotary-note').textContent).toBe(
      'Rotary Mode is on, so jobs start where the laser head is.',
    );
    expect(screen.queryByText('Set here')).toBeNull();

    act(() => {
      useMachineStore.setState({
        profiles: [makeMachineProfile({ id: 'rotary', rotary_enabled: false })],
      });
    });
    rerender(<LaserPanel />);
    expect(selectedOptionLabel('Start From')).toBe('User Origin');
    expect((screen.getByRole('combobox', { name: 'Start From' }) as HTMLButtonElement).disabled).toBe(false);
    expect(screen.queryByTestId('start-from-rotary-note')).toBeNull();
  });

  it('keeps the gantry panel flat with its gantry controls', () => {
    setConnectedWithProject();
    render(<LaserPanel />);
    expect(screen.queryByRole('region', { name: 'Light and door' })).toBeNull();
    expect(screen.queryByRole('heading', { name: 'Job' })).toBeNull();
    expect(screen.getByTestId('show-last-position-button')).toBeTruthy();
    expect(screen.getByTestId('save-gcode-button')).toBeTruthy();
    expect(screen.getByTestId('start-from-status')).toBeTruthy();
    expect(screen.getByText('Job Origin')).toBeTruthy();
  });

  it('opens the laser preflight report without starting a job even when the check passes', async () => {
    setConnectedWithProject();
    useMachineStore.setState({ runtimeControllerModel: 'bsl', capabilities: null });
    useBslProfile();
    vi.mocked(machineService.runPreflightCheck).mockResolvedValueOnce({ outcome: 'pass', checks: [] });
    render(<LaserPanel />);
    // Without lens maps there is no Start, but the job can still be checked.
    expect(screen.queryByTestId('start-button')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Check job' }));
    expect(await screen.findByTestId('preflight-dialog')).toBeTruthy();
    expect(machineService.runPreflightCheck).toHaveBeenCalledTimes(1);
    expect(machineService.rehearseBslFrame).not.toHaveBeenCalled();
    expect(machineService.rehearseBslArtwork).not.toHaveBeenCalled();
    expect(machineService.checkBslStop).not.toHaveBeenCalled();
    expect(machineService.startJob).not.toHaveBeenCalled();
  });

  it('compares requested input readings only while the selected controller is ready', async () => {
    vi.mocked(machineService.bslStatusAvailable).mockResolvedValue(true);
    const read = vi.mocked(machineService.readBslInputs)
      .mockResolvedValueOnce({ input_mask: 0x80000000, previous_mask: null })
      .mockResolvedValueOnce({ input_mask: 1, previous_mask: 0x80000000 })
      .mockResolvedValueOnce({ input_mask: 1, previous_mask: 1 })
      .mockRejectedValueOnce(new Error('Laser unavailable'));
    useMachineStore.setState({ runtimeControllerModel: 'bsl', sessionState: 'disconnected' });
    render(<BslDeveloperTools />);
    expect(screen.queryByRole('button', { name: 'Read inputs' })).toBeNull();
    act(() => useMachineStore.setState({ sessionState: 'ready' }));
    const button = await screen.findByRole('button', { name: 'Read inputs' });
    expect(read).not.toHaveBeenCalled();
    fireEvent.click(button);
    expect(await screen.findByText('0x80000000')).toBeTruthy();
    expect(screen.queryByText('Inputs unchanged')).toBeNull();
    fireEvent.click(button);
    expect(await screen.findByText('Changed SDK bits 0 (0 → 1), 31 (1 → 0)')).toBeTruthy();
    fireEvent.click(button);
    expect(await screen.findByText('Inputs unchanged')).toBeTruthy();
    fireEvent.click(button);
    expect(await screen.findByText('Laser unavailable', { exact: false })).toBeTruthy();
    expect(screen.queryByText('0x00000001')).toBeNull();
    act(() => useMachineStore.setState({ sessionState: 'running' }));
    expect(screen.queryByRole('button', { name: 'Read inputs' })).toBeNull();
  });
  it('rehearses artwork source groups in order and replaces them when no paths are active', async () => {
    vi.mocked(machineService.bslStatusAvailable).mockResolvedValue(true);
    vi.mocked(machineService.rehearseBslArtwork)
      .mockResolvedValueOnce({ groups: [
        { source_id: 'diode', strokes: 1, segments: 4, estimated_pwm_high_us: [0.0125, 6.25],
          source_output: { output_bit: 4, value: 16, mask: 16 } },
        { source_id: 'fiber', strokes: 2, segments: 8 },
      ], warnings: [{ message: 'Test planner warning' }] })
      .mockResolvedValueOnce({ groups: [], warnings: [] });
    useProjectStore.setState({ project: makeProject() });
    render(<BslDeveloperTools />);
    const run = await screen.findByRole('button', { name: 'Simulate artwork paths' });
    fireEvent.click(run);
    expect((await screen.findByText(/Simulated diode with output off/)).textContent).toContain('segments 4');
    expect(screen.getByText('Estimated PWM high time 0.0125–6.25 µs.')).toBeDefined();
    expect(screen.getByText('Expected source output OUT5 = 1.')).toBeDefined();
    expect(screen.getByText(/Simulated fiber with output off/).textContent).toContain('segments 8');
    expect(screen.getByText('Test planner warning')).toBeTruthy();
    fireEvent.click(run);
    expect(await screen.findByText('No active marking paths in the enabled artwork.')).toBeTruthy();
    expect(screen.queryByText(/Simulated diode with output off/)).toBeNull();
    expect(machineService.startJob).not.toHaveBeenCalled();
    expect(machineService.frameJob).not.toHaveBeenCalled();
  });
  it('reads the configured Z counter on demand and clears stale counts on error', async () => {
    vi.mocked(machineService.bslStatusAvailable).mockResolvedValue(true);
    const axis = { position_word: 0x40000000, pulses_from_sdk_default: 0, stopped: true,
      zero_signal: false, negative_limit_signal: false, positive_limit_signal: false };
    vi.mocked(machineService.readBslAxes).mockResolvedValueOnce({ status_word: 0x30d, configured_z_axis: 1,
      axes: [axis, { ...axis, position_word: 0x3fff5af9, pulses_from_sdk_default: -42247, zero_signal: true }] })
      .mockRejectedValueOnce('Laser disconnected');
    render(<BslBoardPanel hasBslProfile connected />);
    const button = await screen.findByRole('button', { name: 'Read axis counters' });
    expect(machineService.readBslAxes).not.toHaveBeenCalled();
    fireEvent.click(button);
    expect(await screen.findByText('Axis 1 (Z) · -42,247 pulses from SDK default')).toBeTruthy();
    fireEvent.click(button);
    expect((await screen.findByRole('alert')).textContent).toContain('Laser disconnected');
    expect(screen.queryByText(/42,247/)).toBeNull();
  });

  it('moves the calibrated lift one step from the Focus card and shows where it is', async () => {
    const axis = { position_word: 0, pulses_from_sdk_default: 0, stopped: true,
      zero_signal: false, negative_limit_signal: false, positive_limit_signal: false };
    vi.mocked(machineService.stepBslLift)
      .mockResolvedValueOnce({ status_word: 257, configured_z_axis: 1, axes: [axis, { ...axis, pulses_from_sdk_default: -6400 }] })
      .mockRejectedValueOnce(new Error('Laser disconnected'));
    const card = render(<BslFocusCard sources={[]} ready zAxisIndex={1} />);
    expect(screen.queryByRole('button', { name: 'Raise the lift' })).toBeNull();
    card.rerender(<BslFocusCard sources={[]} ready zAxisIndex={1} liftHalfMmPulses={-3200} />);
    expect(screen.getByRole('status', { name: /Lift position .*Not read yet/ }).textContent).toBe('Z —');
    fireEvent.click(screen.getByRole('button', { name: 'Raise the lift' }));
    await waitFor(() => expect(machineService.stepBslLift).toHaveBeenLastCalledWith(true, 10));
    expect(await screen.findByText('Z +1.00 mm')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Lower the lift' }));
    await waitFor(() => expect(machineService.stepBslLift).toHaveBeenLastCalledWith(false, 10));
    expect((await screen.findByRole('alert')).textContent).toBe('Laser disconnected');
    expect(screen.queryByText('Z +1.00 mm')).toBeNull();
    card.rerender(<BslFocusCard sources={[]} ready={false} zAxisIndex={1} liftHalfMmPulses={-3200} />);
    expect((screen.getByRole('button', { name: 'Raise the lift' }) as HTMLButtonElement).disabled).toBe(true);
    expect(machineService.startJob).not.toHaveBeenCalled();
  });

  it('simulates artwork with a galvo profile on a computer that cannot reach a galvo laser', async () => {
    vi.mocked(machineService.rehearseBslArtwork).mockResolvedValueOnce({
      groups: [{ source_id: 'fiber', strokes: 8, segments: 8 }], warnings: [],
    });
    useProjectStore.setState({ project: makeProject() });
    render(<BslBoardPanel hasBslProfile connected={false} />);
    fireEvent.click(screen.getByRole('button', { name: 'Simulate artwork paths' }));
    expect(await screen.findByText(/Simulated fiber with output off/)).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Read board status' })).toBeNull();
    expect(machineService.startJob).not.toHaveBeenCalled();
  });
  it('rehearses a local galvo project with the job session disconnected and clears stale artwork results', async () => {
    vi.mocked(machineService.bslStatusAvailable).mockResolvedValue(true);
    vi.mocked(machineService.rehearseBslFrame).mockResolvedValueOnce({
      width_mm: 20, height_mm: 10,
      outline_center_mm: { x: 0, y: 0 }, speed_mm_min: 600,
      calibration: { red: { work_area_mm: 170 }, blue: { work_area_mm: 170 } },
      mirror_move_count: 166,
      jumps_from_center_mm: [{ x: -10, y: 5 }, { x: 10, y: 5 }, { x: 10, y: -5 },
        { x: -10, y: -5 }, { x: -10, y: 5 }, { x: 0, y: 0 }],
    });
    useProjectStore.setState({ project: makeProject() });
    useMachineStore.setState({ sessionState: 'disconnected' });
    render(<BslDeveloperTools />);
    fireEvent.click(await screen.findByRole('button', { name: 'Simulate project frame' }));
    expect(await screen.findByText(/Simulated 20 × 10 mm in 166 mirror moves/)).toBeTruthy();
    expect(screen.getByText('X 0, Y 0 mm')).toBeTruthy();
    expect(screen.getByText('600 mm/min')).toBeTruthy();
    expect(screen.getByText(/red 170 mm, blue 170 mm/)).toBeTruthy();
    expect(machineService.readBslBoardStatus).not.toHaveBeenCalled();
    expect(machineService.frameJob).not.toHaveBeenCalled();
    expect(machineService.startJob).not.toHaveBeenCalled();
    act(() => useProjectStore.setState({ project: makeProject() }));
    expect(screen.queryByText(/Simulated 20 × 10 mm/)).toBeNull();
  });
  it('switches the camera light over USB once a galvo laser is connected, and only while it is ready', async () => {
    // This computer reads the laser directly over USB.
    const access = [machineService.bslStatusAvailable, machineService.bslWorkLightConfigured];
    const [status, configured] = access.map((check) => vi.mocked(check).mockReset());
    status.mockResolvedValue(true);
    configured.mockResolvedValue(true);
    try {
      vi.mocked(machineService.setBslWorkLight).mockResolvedValue(undefined);
      useBslProfile();
      useMachineStore.setState({ runtimeControllerModel: 'bsl', sessionState: 'disconnected', capabilities: null });
      render(<LaserPanel />);
      // The door check shares the card and is there from the start. The light needs the connection.
      await screen.findByTestId('bsl-console');
      await waitFor(() => expect(configured).toHaveBeenCalled());
      expect(screen.queryByRole('switch', { name: 'Camera work light' })).toBeNull();
      act(() => useMachineStore.setState({ sessionState: 'running' }));
      const lightSwitch = await screen.findByRole('switch', { name: 'Camera work light' }) as HTMLButtonElement;
      expect(lightSwitch.disabled).toBe(true);
      expect(machineService.setBslWorkLight).not.toHaveBeenCalled();
      act(() => useMachineStore.setState({ sessionState: 'ready' }));
      expect(lightSwitch.disabled).toBe(false);
      await waitFor(() => expect(machineService.setBslWorkLight).toHaveBeenCalledWith('off'));
      fireEvent.click(lightSwitch);
      await waitFor(() => expect(lightSwitch.getAttribute('aria-checked')).toBe('true'));
      expect(machineService.setBslWorkLight).toHaveBeenLastCalledWith('on');
      expect(machineService.startJob).not.toHaveBeenCalled();
    } finally {
      for (const check of access) vi.mocked(check).mockReset().mockResolvedValue(false);
    }
  });
  it('starts a galvo job from the panel only after its preflight passes', async () => {
    setConnectedWithProject();
    const startJob = vi.fn().mockResolvedValue(undefined);
    const runPreflight = vi.fn()
      .mockResolvedValueOnce({ outcome: 'fail', checks: [] })
      .mockResolvedValueOnce({ outcome: 'pass', checks: [] });
    const openPreflightDialog = vi.fn();
    useMachineStore.setState({
      runtimeControllerModel: 'bsl', capabilities: { ...grblCapabilities, can_frame: false },
      startJob, runPreflight, openPreflightDialog,
    });
    usePreviewStore.setState({ state: 'current' });
    render(<LaserPanel />);
    fireEvent.click(screen.getByTestId('start-button'));
    await waitFor(() => expect(openPreflightDialog).toHaveBeenCalledOnce());
    expect(startJob).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId('start-button'));
    await waitFor(() => expect(startJob).toHaveBeenCalledOnce());
  });

  it('keeps developer tools out of Run and honors BSL job capabilities', async () => {
    vi.mocked(machineService.bslStatusAvailable).mockResolvedValue(true);
    setConnectedWithProject(true);
    useMachineStore.setState({ runtimeControllerModel: 'bsl', capabilities: { ...grblCapabilities, can_frame: false } });
    render(<LaserPanel />);
    expect(screen.queryByRole('region', { name: 'Service tools' })).toBeNull();
    expect(screen.getByTestId('start-button')).toBeTruthy();
    expect(screen.queryByTestId('frame-button')).toBeNull();
    expect(screen.queryByTestId('laser-frame-toggle')).toBeNull();
    expect(screen.queryByRole('spinbutton', { name: /^Speed/ })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Simulate project frame' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Stage frame' })).toBeNull();
    // A connection that cannot run jobs offers status and Stop only.
    act(() => useMachineStore.setState({ capabilities: { ...grblCapabilities, can_run_job: false, can_frame: false } }));
    expect(screen.queryByTestId('start-button')).toBeNull();
    expect(screen.getByTestId('bsl-status-only')).toBeTruthy();
    expect(screen.queryByTestId('show-last-position-button')).toBeNull();
    act(() => useMachineStore.setState({ runtimeControllerModel: 'grbl', capabilities: { ...grblCapabilities, reports_absolute_position: false } }));
    const lastPosition = screen.getByTestId('show-last-position-button') as HTMLButtonElement;
    expect(lastPosition.disabled).toBe(true);
    act(() => useMachineStore.setState({ capabilities: grblCapabilities }));
    expect(lastPosition.disabled).toBe(false);
    expect(screen.queryByRole('region', { name: 'Service tools' })).toBeNull();
    expect((screen.getByTestId('start-button') as HTMLButtonElement).disabled).toBe(false);
    expect((screen.getByTestId('frame-button') as HTMLButtonElement).disabled).toBe(false);
    expect(screen.getByTestId('laser-frame-toggle')).toBeTruthy();
  });
  it('keeps Stop available during staging, validation, and execution without a marking job', async () => {
    setConnectedWithProject();
    useMachineStore.setState({
      runtimeControllerModel: 'bsl', capabilities: { ...grblCapabilities, can_frame: false }, jobProgress: null,
    });
    let finish!: () => void;
    vi.mocked(machineService.checkBslStop).mockReturnValueOnce(new Promise(resolve => {
      finish = () => resolve({ outcome: 'stopped', first_busy_ms: 8, elapsed_ms: 1200, stop_to_idle_ms: 27 });
    }));
    render(<><LaserPanel /><BslDeveloperTools /></>);
    fireEvent.click(screen.getByRole('button', { name: /12-second wait/i }));
    act(() => useMachineStore.setState({ sessionState: 'validating' }));
    act(() => useMachineStore.setState({ sessionState: 'running' }));
    await act(async () => finish());
    act(() => useMachineStore.setState({ sessionState: 'ready' }));
    expect(await screen.findByText(/27 ms after Beam Bench sent Stop/)).toBeTruthy();
    for (const state of ['ready', 'validating', 'running', 'paused', 'alarm'] as const) {
      act(() => useMachineStore.setState({ sessionState: state }));
      expect((screen.getByTestId('stop-button') as HTMLButtonElement).disabled).toBe(false);
      // Start waits for an idle laser.
      expect((screen.getByTestId('start-button') as HTMLButtonElement).disabled).toBe(state !== 'ready');
    }
    fireEvent.click(screen.getByTestId('stop-button'));
    await waitFor(() => expect(machineService.emergencyStop).toHaveBeenCalled());
    expect(machineService.startJob).not.toHaveBeenCalled();
  });
  it.each(['uv', 'co2', 'fiber', 'diode'])('offers jobs on a BSL laser with a %s source', (kind) => {
    setConnectedWithProject();
    useMachineStore.setState({
      runtimeControllerModel: 'bsl',
      capabilities: { ...grblCapabilities, can_run_job: true, can_frame: false },
      activeProfileId: 'bsl',
      profiles: [makeMachineProfile({
        id: 'bsl', firmware_type: 'bsl',
        galvo: { field_width_mm: 110, field_height_mm: 110, sources: [{ id: kind, name: kind, kind }] } as never,
      })],
    });
    render(<LaserPanel />);
    expect(screen.queryByTestId('bsl-status-only')).toBeNull();
    expect(screen.getByTestId('start-button')).toBeTruthy();
    expect((screen.getByTestId('stop-button') as HTMLButtonElement).disabled).toBe(false);
  });
  it('shows a connection without lens maps with Stop and points to setup for the rest', async () => {
    vi.mocked(machineService.bslStatusAvailable).mockResolvedValue(true);
    setConnectedWithProject();
    useMachineStore.setState({
      runtimeControllerModel: 'bsl',
      capabilities: { ...grblCapabilities, can_run_job: false, can_frame: false },
    });
    useBslProfile();
    useMachineStore.setState((state) => ({
      profiles: state.profiles.map((profile) => ({
        ...profile,
        galvo: { ...profile.galvo, g3_z_axis_index: 1, g3_lift_half_mm_pulses: 3200 } as never,
      })),
    }));
    render(<LaserPanel />);
    expect((await screen.findByTestId('bsl-status-only')).textContent).toBe(
      "Status and Stop only. Framing, focus and jobs need this laser's own settings. Read them with Set up galvo laser.",
    );
    expect(screen.queryByTestId('job-buttons')).toBeNull();
    expect(screen.queryByTestId('start-button')).toBeNull();
    expect(screen.queryByTestId('pause-button')).toBeNull();
    expect(screen.queryByRole('region', { name: 'Focus' })).toBeNull();
    // Check job remains available independently of developer diagnostics.
    expect(screen.queryByRole('button', { name: 'Read axis counters' })).toBeNull();
    expect(screen.queryByRole('button', { name: /12-second wait/i })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Read board status' })).toBeNull();
    expect(screen.getByRole('button', { name: 'Check job' })).toBeTruthy();
    // Stop is the one command that reaches the laser from this computer, whatever the laser reports.
    for (const state of ['validating', 'running', 'paused', 'ready'] as const) {
      act(() => useMachineStore.setState({ sessionState: state }));
      expect((screen.getByTestId('stop-button') as HTMLButtonElement).disabled).toBe(false);
    }
    await act(async () => { fireEvent.click(screen.getByTestId('stop-button')); });
    expect(machineService.emergencyStop).toHaveBeenCalled();
    vi.mocked(machineService.bslStatusAvailable).mockResolvedValue(false);
  });
  it('offers Start, framing, the lift and autofocus on a USB-only connection on Linux', async () => {
    const platform = vi.spyOn(navigator, 'platform', 'get').mockReturnValue('Linux x86_64');
    try {
      vi.mocked(machineService.bslStatusAvailable).mockResolvedValue(true);
      setConnectedWithProject();
      useMachineStore.setState({
        runtimeControllerModel: 'bsl',
        capabilities: { ...grblCapabilities, can_run_job: true, can_frame: false },
      });
      useBslProfile();
      useMachineStore.setState((state) => ({
        profiles: state.profiles.map((profile) => ({
          ...profile,
          galvo: {
            ...profile.galvo, g3_z_axis_index: 1, g3_lift_half_mm_pulses: 3200,
            sources: [{ id: 'fiber', name: 'Fiber' }],
          } as never,
        })),
      }));
      // The card is drawn before this computer's USB access is known, so let
      // that settle inside act before looking at it.
      await act(async () => { render(<LaserPanel />); });
      const focus = screen.getByRole('region', { name: 'Focus' });
      expect(screen.queryByTestId('bsl-status-only')).toBeNull();
      expect(screen.getByTestId('job-buttons')).toBeTruthy();
      expect(screen.getByTestId('start-button')).toBeTruthy();
      expect(screen.getByRole('button', { name: 'Frame' })).toBeTruthy();
      expect(within(focus).getByRole('button', { name: 'Raise the lift' })).toBeTruthy();
      expect(within(focus).queryByRole('button', { name: 'Center mirrors' })).toBeNull();
      await act(async () => useMachineStore.setState({ sessionState: 'running' }));
      expect((within(focus).getByRole('button', { name: 'Raise the lift' }) as HTMLButtonElement).disabled).toBe(true);
      await act(async () => useMachineStore.setState({ sessionState: 'ready' }));
      expect(within(focus).queryByRole('note')).toBeNull();
      expect(within(focus).getAllByRole('button', { name: /Autofocus/ }).length).toBeGreaterThan(0);
      expect(screen.queryByRole('button', { name: 'Read axis counters' })).toBeNull();
    } finally {
      platform.mockRestore();
      vi.mocked(machineService.bslStatusAvailable).mockResolvedValue(false);
    }
  });
  it.each(['MacIntel', 'Win32'])('offers autofocus on a USB-only connection on %s', async (name) => {
    const platform = vi.spyOn(navigator, 'platform', 'get').mockReturnValue(name);
    try {
      vi.mocked(machineService.bslStatusAvailable).mockResolvedValue(true);
      setConnectedWithProject();
      useMachineStore.setState({
        runtimeControllerModel: 'bsl',
        capabilities: { ...grblCapabilities, can_run_job: true, can_frame: false },
      });
      useBslProfile();
      useMachineStore.setState((state) => ({
        profiles: state.profiles.map((profile) => ({
          ...profile,
          galvo: {
            ...profile.galvo, g3_z_axis_index: 1, g3_lift_half_mm_pulses: 3200,
            sources: [{ id: 'fiber', name: 'Fiber' }],
          } as never,
        })),
      }));
      await act(async () => { render(<LaserPanel />); });
      const focus = screen.getByRole('region', { name: 'Focus' });
      expect(within(focus).getByRole('button', { name: 'Raise the lift' })).toBeTruthy();
      expect(within(focus).queryByRole('note')).toBeNull();
      expect(within(focus).getByRole('button', { name: 'Autofocus' })).toBeTruthy();
    } finally {
      platform.mockRestore();
      vi.mocked(machineService.bslStatusAvailable).mockResolvedValue(false);
    }
  });
  it('keeps the reason the last job stopped until it is dismissed', () => {
    setConnectedWithProject();
    useMachineStore.setState({ lastJobFailure: 'Controller reported an alarm' });
    render(<LaserPanel />);
    expect(screen.getByTestId('last-job-failure').textContent).toContain('Controller reported an alarm');
    fireEvent.click(screen.getByText('Dismiss'));
    expect(useMachineStore.getState().lastJobFailure).toBeNull();
    expect(screen.queryByTestId('last-job-failure')).toBeNull();
  });

  it('edits the shared framing speed beside Frame and sends the new value', async () => {
    setConnectedWithProject(true);
    vi.mocked(machineService.frameJob).mockResolvedValueOnce(makeJobProgress({ state: 'running' }));
    render(<LaserPanel />);
    const input = screen.getByRole('spinbutton', { name: /^Speed/ });
    fireEvent.change(input, { target: { value: '2400' } });
    fireEvent.blur(input);
    expect(useUiStore.getState().moveWindowJogFeedRateMmMin).toBe(2400);
    fireEvent.click(screen.getByTestId('frame-button'));
    fireEvent.click(screen.getByText('Confirm Frame'));
    await waitFor(() => expect(machineService.frameJob).toHaveBeenCalledWith('rectangular', undefined, false, 2400));
  });

  it.each([
    { unit: 'mm' as const, time: 'seconds' as const, value: '25', mmMin: 1500 },
    { unit: 'inches' as const, time: 'minutes' as const, value: '10', mmMin: 254 },
  ])('converts framing speed from $unit/$time', ({ unit, time, value, mmMin }) => {
    setConnectedWithProject();
    useAppStore.setState({ settings: makeAppSettings({ display_unit: unit, speed_time_unit: time }) });
    render(<LaserPanel />);
    const input = screen.getByRole('spinbutton', { name: /^Speed/ });
    fireEvent.change(input, { target: { value } });
    fireEvent.blur(input);
    expect(useUiStore.getState().moveWindowJogFeedRateMmMin).toBeCloseTo(mmMin);
  });

  it('disables framing speed while a job is active', () => {
    setConnectedWithProject();
    useMachineStore.setState({ sessionState: 'running', jobProgress: makeJobProgress({ state: 'running' }) });
    render(<LaserPanel />);
    const input = screen.queryByRole('spinbutton', { name: /^Speed/ });
    // Some panel layouts hide framing options entirely while running.
    if (input) expect((input as HTMLInputElement).disabled).toBe(true);
  });

  it('renders the connection state row with its label', () => {
    useProjectStore.setState({
      project: makeProject({
        layers: [],
        objects: [],
        start_from: 'absolute_coords',
        job_origin: 'top_left',
      }),
    });
    render(<LaserPanel />);
    expect(within(screen.getByTestId('connection-bar')).getByText('Disconnected')).toBeDefined();
  });

  it.each([
    ['jog', 'Jog'],
    ['home', 'Home'],
  ] as const)('names the run state in the connection row while a ready machine moves (%s)', (runState, word) => {
    setConnectedWithProject();
    useMachineStore.setState({ machineStatus: makeMachineStatus({ run_state: runState }) });
    render(<LaserPanel />);
    const bar = screen.getByTestId('connection-bar');
    expect(within(bar).getByText(word)).toBeDefined();
    expect(bar.querySelector('.bg-bb-accent')).not.toBeNull();
  });

  it('renders profile selection and opens device settings', () => {
    useProjectStore.setState({
      project: makeProject({
        layers: [],
        objects: [],
        start_from: 'absolute_coords',
        job_origin: 'top_left',
      }),
    });
    render(<LaserPanel />);

    const devicesRow = screen.getByTestId('devices-row');
    expect(devicesRow).toBeDefined();
    expect(screen.getByTestId('profile-select')).toBeDefined();

    const devicesBtn = screen.getByTestId('devices-button');
    expect(devicesBtn.getAttribute('aria-label')).toBe('Manage Machine Profiles...');

    fireEvent.click(devicesBtn);
    expect(screen.getByTestId('devices-dialog')).toBeDefined();
  });

  it('keeps Stop while hiding unsupported Pause and Resume during galvo jobs', () => {
    setConnectedWithProject();
    useBslProfile();
    useMachineStore.setState({ runtimeControllerModel: 'bsl', capabilities: { ...grblCapabilities, can_pause_resume: false } });
    render(<LaserPanel />);
    for (const state of ['running', 'paused']) {
      act(() => useMachineStore.setState({ jobProgress: { state } as never }));
      expect(screen.queryByTestId('pause-button')).toBeNull();
      expect(screen.queryByTestId('resume-button')).toBeNull();
      expect(screen.getByTestId('stop-button')).toBeDefined();
    }
  });

  it('renders large Pause/Stop/Start buttons when connected', () => {
    setConnectedWithProject();
    render(<LaserPanel />);

    expect(screen.getByTestId('job-buttons')).toBeDefined();
    expect(screen.getByTestId('pause-button')).toBeDefined();
    expect(screen.getByTestId('stop-button')).toBeDefined();
    expect(screen.getByTestId('start-button')).toBeDefined();
  });

  it('shows User Origin state and can set it from the current position', async () => {
    setConnectedWithProject();
    useProjectStore.setState({
      project: makeProject({
        layers: [],
        objects: [],
        start_from: 'user_origin',
        job_origin: 'center',
        user_origin: null,
      }),
    });

    render(<LaserPanel />);
    expect(screen.getByText('Not set')).toBeDefined();
    expect((screen.getByTestId('frame-button') as HTMLButtonElement).disabled).toBe(true);

    fireEvent.click(screen.getByRole('button', { name: 'Set here' }));
    await waitFor(() => expect(machineService.setWorkOrigin).toHaveBeenCalledOnce());
    expect(screen.getByText(/Saved at X 10.0, Y 20.0 mm/)).toBeDefined();
  });

  it('shows controller holds and keeps Stop available through door recovery', () => {
    setConnectedWithProject();
    useMachineStore.setState({
      sessionState: 'running',
      machineStatus: makeMachineStatus({ run_state: 'hold', pin_states: 'X' }),
      jobProgress: makeJobProgress({ state: 'paused', grbl_pause: 'waiting' }),
    });
    render(<LaserPanel />);
    expect(screen.getByTestId('connection-bar').textContent).toContain('Hold');
    expect(screen.getByText('Active limit switches (X)')).toBeDefined();
    const resume = screen.getByTestId('resume-button') as HTMLButtonElement;
    expect(resume.disabled).toBe(true);
    for (const pause of ['door_open', 'ready', 'resuming'] as const) {
      act(() => useMachineStore.setState({
        sessionState: 'paused',
        machineStatus: makeMachineStatus({ run_state: 'door' }),
        jobProgress: makeJobProgress({ state: 'paused', grbl_pause: pause }),
      }));
      expect(screen.getByTestId('connection-bar').textContent).toContain('Door');
      expect(screen.queryByText('Active limit switches (X)')).toBeNull();
      expect(resume.disabled).toBe(pause !== 'ready');
      expect((screen.getByTestId('stop-button') as HTMLButtonElement).disabled).toBe(false);
    }
  });

  it('shows Resume button instead of Start when paused', () => {
    useMachineStore.setState({
      sessionState: 'paused',
      machineStatus: makeMachineStatus({ run_state: 'hold' }),
      profiles: [],
      jobProgress: makeJobProgress({ state: 'paused', total_lines: 100, acknowledged_lines: 50 }),
    });
    useProjectStore.setState({
      project: makeProject({
        layers: [],
        objects: [],
        start_from: 'absolute_coords',
        job_origin: 'top_left',
      }),
    });

    render(<LaserPanel />);
    expect(screen.getByTestId('resume-button')).toBeDefined();
    expect(screen.queryByTestId('start-button')).toBeNull();
  });

  it('offers overrides during a job only on a machine that can change them', () => {
    setConnectedWithProject();
    useMachineStore.setState({
      jobProgress: makeJobProgress({ state: 'running', total_lines: 100, acknowledged_lines: 50 }),
      machineStatus: makeMachineStatus({ run_state: 'run' }),
    });
    const { unmount } = render(<LaserPanel />);
    expect(screen.getByTestId('override-controls')).toBeTruthy();
    unmount();

    useMachineStore.setState({ capabilities: { ...grblCapabilities, can_adjust_overrides: false } });
    render(<LaserPanel />);
    expect(screen.queryByTestId('override-controls')).toBeNull();
  });

  it('shows the planned source during a galvo job and clears it when the job ends', async () => {
    setConnectedWithProject();
    useBslProfile();
    const job = makeJobProgress({ state: 'running', planned_laser_source: 'fiber' });
    useMachineStore.setState({ runtimeControllerModel: 'bsl', jobProgress: job });
    await act(async () => { render(<LaserPanel />); });
    const source = () => screen.getByText('Planned source').parentElement?.textContent;
    expect(source()).toContain('Fiber');
    act(() => useMachineStore.setState({ jobProgress: { ...job, planned_laser_source: 'diode' } }));
    expect(source()).toContain('Diode');
    act(() => useMachineStore.setState({ jobProgress: { ...job, state: 'cancelled' } }));
    expect(screen.queryByText('Planned source')).toBeNull();
  });

  it('routes the single Stop button through the broader software reset path', async () => {
    setConnectedWithProject();
    useMachineStore.setState({
      jobProgress: makeJobProgress({ state: 'running', total_lines: 100, acknowledged_lines: 50 }),
      machineStatus: makeMachineStatus({ run_state: 'run' }),
    });
    render(<LaserPanel />);

    fireEvent.click(screen.getByTestId('stop-button'));

    await waitFor(() => {
      expect(machineService.emergencyStop).toHaveBeenCalled();
    });
    expect(machineService.cancelJob).not.toHaveBeenCalled();
  });

  it('frames the whole job unless Selection only is on, then only the selection', async () => {
    setConnectedWithProject(true);
    useProjectStore.setState({ selectedObjectIds: ['star'] });
    vi.mocked(machineService.frameJob).mockResolvedValue(makeJobProgress({ state: 'completed' }));
    render(<LaserPanel />);
    fireEvent.click(screen.getByTestId('frame-button'));
    fireEvent.click(screen.getByTestId('frame-button'));
    await waitFor(() => expect(machineService.frameJob).toHaveBeenCalledTimes(1));
    expect(vi.mocked(machineService.frameJob).mock.calls[0]?.[1]).toBeUndefined();

    act(() => useMachineStore.setState({ jobProgress: null, loading: false }));
    fireEvent.click(screen.getByTestId('frame-selection-toggle'));
    fireEvent.click(screen.getByTestId('frame-button'));
    fireEvent.click(screen.getByTestId('frame-button'));
    await waitFor(() => expect(machineService.frameJob).toHaveBeenCalledTimes(2));
    expect(vi.mocked(machineService.frameJob).mock.calls[1]?.[1]).toEqual(['star']);
  });

  it('finishes the active continuous lap and waits for completion and idle before enabling Start', async () => {
    setConnectedWithProject(true);
    const progress = makeJobProgress({
      state: 'running',
      continuous_frame: { id: 'frame-1', finishing: false },
    });
    vi.mocked(machineService.frameJob).mockResolvedValueOnce(progress);
    render(<LaserPanel />);
    fireEvent.click(screen.getByTestId('frame-button'));
    fireEvent.click(screen.getByTestId('frame-button'));

    const finish = await screen.findByRole('button', { name: 'Finish Framing' }) as HTMLButtonElement;
    const start = screen.getByTestId('start-button') as HTMLButtonElement;
    const stop = screen.getByTestId('stop-button') as HTMLButtonElement;
    expect(start.disabled).toBe(true);
    fireEvent.click(finish, { shiftKey: true });
    expect(machineService.finishFraming).toHaveBeenCalledWith('frame-1');
    expect(machineService.frameJob).toHaveBeenCalledTimes(1);
    expect(machineService.emergencyStop).not.toHaveBeenCalled();

    act(() => useMachineStore.setState({
      jobProgress: { ...progress, continuous_frame: { id: 'frame-1', finishing: true } },
      sessionState: 'running',
      machineStatus: makeMachineStatus({ run_state: 'run' }),
    }));
    expect((screen.getByRole('button', { name: 'Finishing Framing…' }) as HTMLButtonElement).disabled).toBe(true);
    expect(start.disabled).toBe(true);
    expect(stop.disabled).toBe(false);

    act(() => useMachineStore.setState({ jobProgress: { ...progress, state: 'completed' } }));
    expect(start.disabled).toBe(true);
    act(() => useMachineStore.setState({
      sessionState: 'ready',
      machineStatus: makeMachineStatus({ run_state: 'idle' }),
    }));
    expect(start.disabled).toBe(false);
    expect(screen.getByTestId('frame-button').textContent).toBe('Frame');
  });

  it('red Stop still uses emergency stop while finishing a frame', async () => {
    setConnectedWithProject();
    useMachineStore.setState({
      sessionState: 'running',
      jobProgress: makeJobProgress({
        state: 'running',
        continuous_frame: { id: 'frame-1', finishing: true },
      }),
    });
    render(<LaserPanel />);
    fireEvent.click(screen.getByTestId('stop-button'));

    await waitFor(() => expect(machineService.emergencyStop).toHaveBeenCalledTimes(1));
    expect(machineService.finishFraming).not.toHaveBeenCalled();
  });

  it('hides job buttons when disconnected', () => {
    useMachineStore.setState({ sessionState: 'disconnected', profiles: [] });
    useProjectStore.setState({
      project: makeProject({
        layers: [],
        objects: [],
        start_from: 'absolute_coords',
        job_origin: 'top_left',
      }),
    });

    render(<LaserPanel />);
    expect(screen.queryByTestId('job-buttons')).toBeNull();
  });

  it('omits machine-positioning controls that belong in the Move panel', () => {
    setConnectedWithProject();
    render(<LaserPanel />);

    expect(screen.queryByTestId('home-button')).toBeNull();
    expect(screen.queryByTestId('goto-origin-button')).toBeNull();
    expect(screen.queryByTestId('clear-user-origin-button')).toBeNull();
    expect(screen.queryByText('Set User Origin')).toBeNull();
  });

  it('keeps idle controls visible while the first status snapshot is pending', () => {
    setConnectedWithProject();
    useMachineStore.setState({ machineStatus: null });

    render(<LaserPanel />);

    expect(screen.getByTestId('frame-button').textContent).toBe('Frame');
  });

  it('shows but disables machine-position controls when connected and not idle', () => {
    setConnectedWithProject();
    useMachineStore.setState({
      machineStatus: makeMachineStatus({ run_state: 'run' }),
    });

    render(<LaserPanel />);

    expect((screen.getByTestId('frame-button') as HTMLButtonElement).disabled).toBe(true);
  });

  it('blocks frame controls when GRBL is alarm locked', async () => {
    setConnectedWithProject();
    useMachineStore.setState({
      sessionState: 'alarm',
      machineStatus: makeMachineStatus({ run_state: 'alarm' }),
    });

    render(<LaserPanel />);

    expect(screen.getByText('Alarm')).toBeDefined();
    expect((screen.getByTestId('frame-button') as HTMLButtonElement).disabled).toBe(true);
    expect(screen.queryByTestId('unlock-button')).toBeNull();
  });

  it('confirming a frame records the frame job so polling continues streaming it', async () => {
    setConnectedWithProject(true);
    const progress = makeJobProgress({ state: 'running', sent_lines: 3, acknowledged_lines: 1 });
    vi.mocked(machineService.frameJob).mockResolvedValueOnce(progress);

    render(<LaserPanel />);

    fireEvent.click(screen.getByTestId('frame-button'));
    expect(screen.getByText('Confirm Frame')).toBeDefined();
    expect(
      screen.getByText(
        'Frame will move laser head around project bounds with the laser off. Ensure work area is clear.',
      ),
    ).toBeDefined();

    fireEvent.click(screen.getByText('Confirm Frame'));

    await waitFor(() => {
      expect(machineService.frameJob).toHaveBeenCalledWith('rectangular', undefined, false, 1000);
    });
    expect(useMachineStore.getState().jobProgress).toEqual(progress);
    expect(screen.getByTestId('job-progress-bar')).toBeDefined();
  });

  it('keeps D1 framing laser-off even with Shift held', async () => {
    setConnectedWithProject(true);
    useMachineStore.setState({ controllerSelection: { mode: 'known_driver', driver: 'xtool_d1' } });
    vi.mocked(machineService.frameJob).mockResolvedValueOnce(makeJobProgress({ state: 'ready_to_run' }));
    render(<LaserPanel />);
    expect((screen.getByTestId('laser-frame-toggle') as HTMLInputElement).disabled).toBe(true);
    fireEvent.mouseMove(screen.getByTestId('frame-button'), { shiftKey: true });
    expect(screen.getByTestId('frame-button').textContent).toBe('Frame');
    fireEvent.click(screen.getByTestId('frame-button'), { shiftKey: true });
    expect(screen.getByTestId('frame-button').textContent).toBe('Confirm Frame');
    fireEvent.click(screen.getByTestId('frame-button'));
    await waitFor(() => expect(machineService.frameJob).toHaveBeenCalledWith('rectangular', undefined, false, 1000));
  });

  it('shift-held frame shows laser-on state before confirmation and passes the one-shot override', async () => {
    setConnectedWithProject(true);
    vi.mocked(machineService.frameJob).mockResolvedValueOnce(makeJobProgress({ state: 'running' }));
    render(<LaserPanel />);

    const frameButton = screen.getByTestId('frame-button');
    fireEvent.mouseMove(frameButton, { shiftKey: true });
    expect(screen.getByText('Frame: Laser On', { selector: 'button' })).toBeDefined();

    fireEvent.click(screen.getByText('Frame: Laser On', { selector: 'button' }), {
      shiftKey: true,
    });
    expect(screen.getByText('Confirm Laser Frame')).toBeDefined();

    fireEvent.click(screen.getByText('Confirm Laser Frame'), { shiftKey: true });

    await waitFor(() => {
      expect(machineService.frameJob).toHaveBeenCalledWith('rectangular', undefined, true, 1000);
    });
  });

  it('requires a fresh confirmation if Shift changes in either direction', () => {
    setConnectedWithProject(true);
    render(<LaserPanel />);
    const button = screen.getByTestId('frame-button');
    fireEvent.click(button);
    fireEvent.click(button, { shiftKey: true });
    expect(screen.getByText('Confirm Laser Frame')).toBeDefined();
    fireEvent.click(button);
    expect(machineService.frameJob).not.toHaveBeenCalled();
  });

  it('offers a visible one-shot low-power laser frame option', async () => {
    setConnectedWithProject(true);
    vi.mocked(machineService.frameJob).mockResolvedValueOnce(makeJobProgress({ state: 'running' }));
    render(<LaserPanel />);

    fireEvent.click(screen.getByTestId('laser-frame-toggle'));
    expect(screen.getByText('Frame: Laser On', { selector: 'button' })).toBeDefined();

    fireEvent.click(screen.getByText('Frame: Laser On', { selector: 'button' }));
    expect(screen.getByText('Confirm Laser Frame')).toBeDefined();
    fireEvent.click(screen.getByText('Confirm Laser Frame'));

    await waitFor(() => {
      expect(machineService.frameJob).toHaveBeenCalledWith('rectangular', undefined, true, 1000);
    });
    act(() => useMachineStore.setState({ jobProgress: null }));
    await waitFor(() => {
      expect(screen.getByTestId('laser-frame-toggle')).toBeDefined();
    });
    expect((screen.getByTestId('laser-frame-toggle') as HTMLInputElement).checked).toBe(false);
  });

  it('renders Save GCode button and calls previewService.exportGcode()', () => {
    setConnectedWithProject();
    render(<LaserPanel />);

    const saveBtn = screen.getByTestId('save-gcode-button');
    expect(saveBtn.textContent).toBe('Save GCode');
    fireEvent.click(saveBtn);
    expect(previewService.exportGcode).toHaveBeenCalled();
  });

  it('does not continue into preflight/start when preview bootstrap fails', async () => {
    const generatePreview = vi.fn().mockResolvedValue(false);
    const runPreflight = vi.fn().mockResolvedValue({ outcome: 'pass', checks: [] });
    const startJob = vi.fn().mockResolvedValue(undefined);

    setConnectedWithProject();
    useMachineStore.setState({ runPreflight, startJob });
    usePreviewStore.setState({ state: 'idle', generatePreview });

    render(<LaserPanel />);

    fireEvent.click(screen.getByTestId('start-button'));

    await waitFor(() => {
      expect(generatePreview).toHaveBeenCalled();
    });
    expect(runPreflight).not.toHaveBeenCalled();
    expect(startJob).not.toHaveBeenCalled();
  });

  it.each(['preview', 'preflight'])('E-stop cancels a Start waiting for %s', async (phase) => {
    let release!: () => void;
    const pending = new Promise<void>((resolve) => { release = resolve; });
    const generatePreview = vi.fn(async () => {
      if (phase === 'preview') await pending;
      return true;
    });
    const runPreflight = vi.fn(async () => {
      if (phase === 'preflight') await pending;
      return { outcome: 'pass' as const, checks: [] };
    });
    const startJob = vi.fn().mockResolvedValue(undefined);
    const openPreflightDialog = vi.fn();
    setConnectedWithProject();
    useMachineStore.setState({ runPreflight, startJob, openPreflightDialog });
    usePreviewStore.setState({ state: 'idle', generatePreview });
    render(<LaserPanel />);
    fireEvent.click(screen.getByTestId('start-button'));
    await waitFor(() => expect(phase === 'preview' ? generatePreview : runPreflight).toHaveBeenCalled());
    await act(async () => { await useMachineStore.getState().emergencyStop(); });
    await act(async () => { release(); });
    await waitFor(() => expect(screen.getByTestId('start-button').hasAttribute('disabled')).toBe(false));
    expect(startJob).not.toHaveBeenCalled();
    expect(openPreflightDialog).not.toHaveBeenCalled();
    if (phase === 'preview') expect(runPreflight).not.toHaveBeenCalled();
    // A new, deliberate click after the stop is allowed.
    fireEvent.click(screen.getByTestId('start-button'));
    await waitFor(() => expect(startJob).toHaveBeenCalledOnce());
  });

  it('disables Start while preview bootstrap is pending', async () => {
    let resolvePreview!: (value: boolean) => void;
    const generatePreview = vi.fn().mockImplementation(
      () =>
        new Promise<boolean>((resolve) => {
          resolvePreview = resolve;
        }),
    );

    setConnectedWithProject();
    useMachineStore.setState({
      runPreflight: vi.fn().mockResolvedValue({ outcome: 'pass', checks: [] }),
      startJob: vi.fn().mockResolvedValue(undefined),
    });
    usePreviewStore.setState({ state: 'idle', generatePreview });

    render(<LaserPanel />);

    const startButton = screen.getByTestId('start-button');
    expect((startButton as HTMLButtonElement).disabled).toBe(false);

    fireEvent.click(startButton);

    await waitFor(() => {
      expect((startButton as HTMLButtonElement).disabled).toBe(true);
    });

    await act(async () => resolvePreview(true));
  });

  it('does not emit an error toast when Save GCode is cancelled', async () => {
    const push = vi.fn();
    const exportGcode = vi.fn().mockRejectedValueOnce(new Error('Export cancelled'));
    useNotificationStore.setState({ push });
    setConnectedWithProject();
    useProjectStore.setState({ exportGcode });

    render(<LaserPanel />);
    fireEvent.click(screen.getByTestId('save-gcode-button'));

    await waitFor(() => {
      expect(exportGcode).toHaveBeenCalled();
    });
    expect(push).not.toHaveBeenCalled();
  });

  it('hides shelved selection job options and clears stale session state', async () => {
    useMachineStore.setState({
      sessionState: 'ready',
      machineStatus: makeMachineStatus({ run_state: 'idle' }),
      profiles: [],
      jobProgress: null,
    });
    useUiStore.setState({
      jobOptions: { cut_selected_graphics: true, use_selection_origin: false },
    });
    useProjectStore.setState({
      project: makeProject({
        layers: [],
        objects: [],
        start_from: 'current_position',
        job_origin: 'top_left',
      }),
    });

    render(<LaserPanel />);

    expect(screen.queryByTestId('cut-selected-graphics-checkbox')).toBeNull();
    expect(screen.queryByTestId('use-selection-origin-checkbox')).toBeNull();

    await waitFor(() => {
      expect(useUiStore.getState().jobOptions).toEqual({
        cut_selected_graphics: false,
        use_selection_origin: false,
      });
    });
  });

  it('optimization modal edits a local draft and persists only on OK', async () => {
    useMachineStore.setState({
      sessionState: 'ready',
      machineStatus: makeMachineStatus({ run_state: 'idle' }),
      profiles: [],
      jobProgress: null,
    });
    const setOptimization = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({
      project: makeProject({
        layers: [],
        objects: [],
        start_from: 'absolute_coords',
        job_origin: 'top_left',
        optimization: {
          enabled: true,
          ordering: ['layer', 'priority'],
          inner_first: false,
          direction_order: 'none',
          reduce_travel: false,
          hide_backlash: false,
          reduce_direction_changes: false,
          choose_best_start: false,
          choose_corners: false,
          choose_best_direction: false,
          remove_overlapping: false,
          remove_overlap_tolerance_mm: 0.05,
          start_point_x: null,
          start_point_y: null,
          finish_position: 'origin',
          finish_x: null,
          finish_y: null,
        },
      }),
      setOptimization,
    });

    render(<LaserPanel />);

    fireEvent.click(screen.getByTestId('optimization-settings-button'));
    const reduceTravel = screen.getByTestId('reduce-travel') as HTMLInputElement;
    expect(reduceTravel.checked).toBe(false);

    fireEvent.click(reduceTravel);
    expect(setOptimization).not.toHaveBeenCalled();
    fireEvent.click(screen.getByText('OK'));
    await waitFor(() => {
      expect(setOptimization).toHaveBeenCalledWith(
        expect.objectContaining({ reduce_travel: true }),
      );
    });
  });

  it('optimization modal converts custom start and finish points between display units and mm', async () => {
    useMachineStore.setState({
      sessionState: 'ready',
      machineStatus: makeMachineStatus({ run_state: 'idle' }),
      profiles: [],
      jobProgress: null,
    });
    const setOptimization = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({
      project: makeProject({
        layers: [],
        objects: [],
        start_from: 'absolute_coords',
        job_origin: 'top_left',
        optimization: {
          enabled: true,
          ordering: ['layer', 'priority'],
          inner_first: false,
          direction_order: 'none',
          reduce_travel: false,
          hide_backlash: false,
          reduce_direction_changes: false,
          choose_best_start: false,
          choose_corners: false,
          choose_best_direction: false,
          remove_overlapping: false,
          remove_overlap_tolerance_mm: 0.05,
          start_point_x: 25.4,
          start_point_y: 50.8,
          finish_position: 'custom_xy',
          finish_x: 76.2,
          finish_y: 0,
        },
      }),
      setOptimization,
    });
    useAppStore.setState({
      settings: { display_unit: 'inches', speed_time_unit: 'minutes' } as never,
    });

    render(<LaserPanel />);
    fireEvent.click(screen.getByTestId('optimization-settings-button'));

    // Backend mm values render converted to inches.
    expect((screen.getByTestId('start-point-x') as HTMLInputElement).value).toBe('1');
    expect((screen.getByTestId('start-point-y') as HTMLInputElement).value).toBe('2');
    expect((screen.getByTestId('finish-x') as HTMLInputElement).value).toBe('3');

    // Typed inches commit back as millimeters.
    fireEvent.change(screen.getByTestId('start-point-x'), { target: { value: '4' } });
    fireEvent.change(screen.getByTestId('finish-y'), { target: { value: '0.5' } });
    fireEvent.click(screen.getByText('OK'));

    await waitFor(() => {
      expect(setOptimization).toHaveBeenCalled();
    });
    const committed = setOptimization.mock.calls[0][0];
    expect(committed.start_point_x).toBeCloseTo(101.6);
    expect(committed.start_point_y).toBeCloseTo(50.8);
    expect(committed.finish_x).toBeCloseTo(76.2);
    expect(committed.finish_y).toBeCloseTo(12.7);
  });

  it('optimization modal Cancel discards draft changes', () => {
    useMachineStore.setState({
      sessionState: 'ready',
      machineStatus: makeMachineStatus({ run_state: 'idle' }),
      profiles: [],
      jobProgress: null,
    });
    const setOptimization = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({
      project: makeProject({
        layers: [],
        objects: [],
        start_from: 'absolute_coords',
        job_origin: 'top_left',
      }),
      setOptimization,
    });

    render(<LaserPanel />);

    fireEvent.click(screen.getByTestId('optimization-settings-button'));
    fireEvent.click(screen.getByTestId('reduce-travel'));
    fireEvent.click(screen.getByText('Cancel'));

    expect(setOptimization).not.toHaveBeenCalled();
    expect(screen.queryByTestId('optimization-modal')).toBeNull();
  });

  it('Show Last Position button toggles uiStore state', () => {
    useProjectStore.setState({
      project: makeProject({
        layers: [],
        objects: [],
        start_from: 'absolute_coords',
        job_origin: 'top_left',
      }),
    });

    render(<LaserPanel />);

    const btn = screen.getByTestId('show-last-position-button');
    expect(btn).toBeDefined();
    expect(useUiStore.getState().showLastPosition).toBe(false);

    fireEvent.click(btn);
    expect(useUiStore.getState().showLastPosition).toBe(true);

    fireEvent.click(btn);
    expect(useUiStore.getState().showLastPosition).toBe(false);
  });

  it('hides the Job Origin picker in Absolute Coords without mutating the saved anchor', () => {
    useMachineStore.setState({
      sessionState: 'ready',
      machineStatus: makeMachineStatus({ run_state: 'idle' }),
      profiles: [],
      jobProgress: null,
    });
    useProjectStore.setState({
      project: makeProject({
        layers: [],
        objects: [],
        start_from: 'absolute_coords',
        job_origin: 'center',
      }),
    });

    render(<LaserPanel />);

    expect(screen.queryByRole('radiogroup', { name: 'Job Origin' })).toBeNull();
    expect(screen.getByTestId('start-from-status').textContent).toContain('Job Origin has no effect.');
    expect(useProjectStore.getState().project?.job_origin).toBe('center');
  });

  it('renders the start-from status variants when start_from changes', () => {
    useMachineStore.setState({
      sessionState: 'ready',
      machineStatus: makeMachineStatus({ run_state: 'idle' }),
      profiles: [],
      jobProgress: null,
    });
    const project = makeProject({
      layers: [],
      objects: [],
      start_from: 'absolute_coords',
      job_origin: 'top_left',
    });
    useProjectStore.setState({ project });

    const { rerender } = render(<LaserPanel />);
    expect(
      screen.getByText('Artwork runs where you placed it on the bed. Job Origin has no effect.'),
    ).toBeDefined();

    act(() => {
      useProjectStore.setState({ project: { ...project, start_from: 'current_position' } });
    });
    rerender(<LaserPanel />);
    expect(
      screen.getByText('Choose the point on your artwork that lines up with the current laser head position.'),
    ).toBeDefined();

    act(() => {
      useProjectStore.setState({ project: { ...project, start_from: 'user_origin' } });
    });
    rerender(<LaserPanel />);
    expect(
      screen.getByText('Choose the point on your artwork that lines up with your saved User Origin.'),
    ).toBeDefined();
  });

  it('shows the active profile in the profile selector', () => {
    useMachineStore.setState({
      sessionState: 'ready',
      profiles: [makeMachineProfile({ id: 'p1', name: 'Thunder Laser' })],
      activeProfileId: 'p1',
    });
    useProjectStore.setState({
      project: makeProject({
        layers: [],
        objects: [],
        start_from: 'absolute_coords',
        job_origin: 'top_left',
      }),
    });

    render(<LaserPanel />);
    expect(selectedOptionLabel('Machine profile')).toBe('Thunder Laser');
  });

  it('lets disconnected users choose a machine profile from Laser Control', async () => {
    const setActiveProfile = vi.fn().mockResolvedValue(undefined);
    useMachineStore.setState({
      sessionState: 'disconnected',
      profiles: [makeMachineProfile({ id: 'p1', name: 'Thunder Laser' })],
      activeProfileId: null,
      setActiveProfile,
    });
    useProjectStore.setState({
      project: makeProject({
        layers: [],
        objects: [],
        start_from: 'absolute_coords',
        job_origin: 'top_left',
      }),
    });

    render(<LaserPanel />);
    expect(screen.getByTestId('profile-select')).toBe(screen.getByRole('combobox', { name: 'Machine profile' }));
    await chooseOptionByValue('Machine profile', 'p1');

    expect(setActiveProfile).toHaveBeenCalledWith('p1');
  });
});

describe('LaserPanel continue a stopped job', () => {
  const summary = {
    job_id: 'j1', project_name: 'Sign', percent_done: 40,
    stopped_at: '2026-12-11T10:00:00Z', blocker: null,
  };

  it('shows_continue_for_recoverable_job', () => {
    setConnectedWithProject();
    useJobRecoveryStore.setState({ summary });
    render(<LaserPanel />);
    expect(screen.getByTestId('continue-job-card').textContent).toContain(
      'Sign stopped 40% of the way through.',
    );
    expect(screen.getByRole('button', { name: 'Continue where it stopped' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Discard' })).toBeTruthy();
  });

  it('shows_blocker_line_instead_of_continue', () => {
    setConnectedWithProject();
    useJobRecoveryStore.setState({
      summary: { ...summary, blocker: 'no_home_switches' },
    });
    render(<LaserPanel />);
    expect(screen.getByTestId('continue-job-card').textContent).toContain(
      "This laser has no home switches, so it can't find its place again. Start the job again.",
    );
    expect(screen.queryByRole('button', { name: 'Continue where it stopped' })).toBeNull();
    expect(screen.getByRole('button', { name: 'Discard' })).toBeTruthy();
  });

  it('a_refused_check_shows_its_line_and_keeps_continue', () => {
    setConnectedWithProject();
    useJobRecoveryStore.setState({ summary, error: 'position_mismatch' });
    render(<LaserPanel />);
    const card = screen.getByTestId('continue-job-card');
    expect(card.textContent).toContain('Sign stopped 40% of the way through.');
    expect(card.textContent).toContain("After homing, the laser isn't where it was");
    expect(screen.getByRole('button', { name: 'Continue where it stopped' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Discard' })).toBeTruthy();
  });

  it('a_blocker_in_the_summary_hides_continue_even_with_a_refusal_line', () => {
    setConnectedWithProject();
    useJobRecoveryStore.setState({
      summary: { ...summary, blocker: 'different_machine' },
      error: 'position_mismatch',
    });
    render(<LaserPanel />);
    expect(screen.queryByRole('button', { name: 'Continue where it stopped' })).toBeNull();
  });

  it('shows_only_the_blocker_for_an_unreadable_set', () => {
    setConnectedWithProject();
    useJobRecoveryStore.setState({
      summary: {
        job_id: null, project_name: null, percent_done: null, stopped_at: null,
        blocker: 'file_damaged',
      },
    });
    render(<LaserPanel />);
    const card = screen.getByTestId('continue-job-card');
    expect(card.textContent).toContain("The saved job can't be read. Start the job again.");
    expect(card.textContent).not.toContain('stopped');
  });

  it('asks_to_connect_when_disconnected', () => {
    useMachineStore.setState({ sessionState: 'disconnected', jobProgress: null });
    useJobRecoveryStore.setState({ summary });
    render(<LaserPanel />);
    expect(screen.getByTestId('continue-job-card').textContent).toContain(
      'Connect the laser to continue.',
    );
    expect(screen.queryByRole('button', { name: 'Continue where it stopped' })).toBeNull();
  });

  it('discard_also_dismisses_the_failure_text', async () => {
    setConnectedWithProject();
    useMachineStore.setState({ lastJobFailure: 'boom' });
    useJobRecoveryStore.setState({ summary });
    render(<LaserPanel />);
    fireEvent.click(screen.getByRole('button', { name: 'Discard' }));
    await waitFor(() => expect(screen.queryByTestId('continue-job-card')).toBeNull());
    expect(useMachineStore.getState().lastJobFailure).toBeNull();
  });
});

describe('starting the next part by itself', () => {
  beforeEach(() => { vi.spyOn(document, 'hasFocus').mockReturnValue(true); });
  /** A connected laser with a counted project, auto-start on, and a countdown due in `secs`. */
  const countingDown = (secs: number, preflightOutcome: 'pass' | 'pass_with_warnings' = 'pass') => {
    setConnectedWithProject();
    const project = useProjectStore.getState().project!;
    useProjectStore.setState({ project: { ...project, production: { parts_done: 1, parts_wanted: 5 } } });
    const startJob = vi.fn().mockResolvedValue(undefined);
    const runPreflight = vi.fn().mockResolvedValue({ outcome: preflightOutcome, checks: [] });
    const openPreflightDialog = vi.fn();
    useMachineStore.setState({ startJob, runPreflight, openPreflightDialog });
    usePreviewStore.setState({ state: 'current' });
    useAutoStartStore.setState({ enabled: true });
    /** A part completed: call once the panel is on screen. */
    const partDone = () => act(() => {
      useAutoStartStore.setState({ countdown: { endsAt: Date.now() + secs * 1000, number: 2, wanted: 5 } });
    });
    return { startJob, runPreflight, openPreflightDialog, partDone };
  };

  it('shows the countdown with a Cancel button in place of Start, and Cancel ends the run', async () => {
    const { startJob, partDone } = countingDown(60);
    render(<LaserPanel />);
    partDone();
    expect(screen.getByTestId('auto-start-countdown').textContent).toBe('Part 2 of 5 starts in 60 s');
    expect(screen.queryByTestId('start-button')).toBeNull();

    fireEvent.click(screen.getByTestId('auto-start-cancel'));

    expect(screen.queryByTestId('auto-start-countdown')).toBeNull();
    expect(screen.getByTestId('start-button')).toBeTruthy();
    expect(useAutoStartStore.getState()).toMatchObject({ enabled: false, countdown: null });
    expect(startJob).not.toHaveBeenCalled();
  });

  it('starts the next part at zero through the same checks as the Start button', async () => {
    const { startJob, runPreflight, partDone } = countingDown(0);
    render(<LaserPanel />);
    partDone();
    await waitFor(() => expect(startJob).toHaveBeenCalledOnce());
    expect(runPreflight).toHaveBeenCalledOnce();
    // Still on for the part after this one.
    expect(useAutoStartStore.getState()).toMatchObject({ enabled: true, countdown: null });
  });

  it('respects warning approval when arming automatic starts without repeat options', async () => {
    const { startJob, partDone } = countingDown(0, 'pass_with_warnings');
    useAutoStartStore.getState().setEnabled(true, true);
    render(<LaserPanel />);
    partDone();
    await waitFor(() => expect(startJob).toHaveBeenCalledWith(true));
  });

  it('keeps a selected API run intact through the panel and honors automatic warning approval', async () => {
    const { startJob, partDone } = countingDown(0, 'pass_with_warnings');
    const selection = ['selected'];
    const jobOptions = { cut_selected_graphics: true, use_selection_origin: true, pause_between_layers: true };
    useAutoStartStore.setState({ allowAdvisories: true, repeatOptions: { ...jobOptions, selected_object_ids: selection, allowAdvisories: true } });
    useProjectStore.setState({ selectedObjectIds: selection });
    useUiStore.setState({ jobOptions });
    render(<LaserPanel />);
    expect(screen.getByTestId('cut-selected-graphics-checkbox')).toBeTruthy();
    expect(useUiStore.getState().jobOptions).toEqual(jobOptions);
    partDone();
    await waitFor(() => expect(startJob).toHaveBeenCalledWith(true));
  });

  it('cancels a selected API repeat when the operator changes the selection', async () => {
    const { startJob, partDone } = countingDown(0);
    const jobOptions = { cut_selected_graphics: true, use_selection_origin: false };
    useAutoStartStore.setState({ repeatOptions: { ...jobOptions, selected_object_ids: ['first'], allowAdvisories: true } });
    useProjectStore.setState({ selectedObjectIds: ['second'] });
    useUiStore.setState({ jobOptions });
    render(<LaserPanel />);
    partDone();
    await waitFor(() => expect(useAutoStartStore.getState().enabled).toBe(false));
    expect(startJob).not.toHaveBeenCalled();
  });

  it('does not accept a warning by itself: it stops and tells the user', async () => {
    const { startJob, openPreflightDialog, partDone } = countingDown(0, 'pass_with_warnings');
    render(<LaserPanel />);
    partDone();
    await waitFor(() => expect(openPreflightDialog).toHaveBeenCalledOnce());
    await waitFor(() => expect(useAutoStartStore.getState().enabled).toBe(false));
    expect(startJob).not.toHaveBeenCalled();
    expect(useNotificationStore.getState().notifications.map((n) => n.message))
      .toContain('Auto-start is off. Press "Start" for the next part.');
  });

  it('stops when the job could not be started', async () => {
    const { startJob, partDone } = countingDown(0);
    startJob.mockImplementation(async () => { useMachineStore.setState({ error: 'refused' }); });
    render(<LaserPanel />);
    partDone();
    await waitFor(() => expect(startJob).toHaveBeenCalledOnce());
    await waitFor(() => expect(useAutoStartStore.getState().enabled).toBe(false));
  });

  it('gives a fresh full warning when the last running status clears', async () => {
    const { startJob, partDone } = countingDown(0);
    useAutoStartStore.setState({delaySecs: 5});
    useMachineStore.setState({
      jobProgress: {state:'completed'} as import('../../../types/machine').JobProgress, sessionState:'running',
      machineStatus: makeMachineStatus({run_state:'run'}),
    });
    render(<LaserPanel />);
    partDone();
    act(() => useMachineStore.setState({sessionState:'ready', machineStatus:makeMachineStatus({run_state:'idle'})}));
    await waitFor(() => expect(useAutoStartStore.getState().countdown!.endsAt).toBeGreaterThan(Date.now() + 3000));
    expect(startJob).not.toHaveBeenCalled();
  });

  it.each([false, true])('allows its own preview progress but no other modal (other=%s)', async (other) => {
    const { startJob, partDone } = countingDown(0);
    let finish!: (ok: boolean) => void;
    usePreviewStore.setState({ state: 'stale', generatePreview: () => new Promise<boolean>(resolve => { finish = resolve; }) });
    render(<LaserPanel />);
    partDone();
    const overlay = render(<>
      <div role="dialog" aria-modal="true" aria-labelledby="preview-generation-title" />
      {other && <div role="dialog" aria-modal="true" />}
    </>);
    await act(async () => { await Promise.resolve(); finish(true); });
    expect(startJob).toHaveBeenCalledTimes(other ? 0 : 1);
    overlay.unmount();
  });

  it('cancels the countdown when BSL framing begins even briefly', () => {
    const { startJob, partDone } = countingDown(60);
    render(<LaserPanel />);
    partDone();
    act(() => {
      useMachineStore.setState({ bslFrame: { id: 'test', projectId: 'job' } });
      useMachineStore.setState({ bslFrame: null });
    });
    expect(useAutoStartStore.getState().enabled).toBe(false);
    expect(startJob).not.toHaveBeenCalled();
  });

  it('does not run preflight if auto-start was disabled during preview', async () => {
    const { startJob, runPreflight, partDone } = countingDown(0);
    let finish!: (ok: boolean) => void;
    const generatePreview = vi.fn(() => new Promise<boolean>(resolve => { finish = resolve; }));
    usePreviewStore.setState({state:'stale',generatePreview});
    render(<LaserPanel />);
    partDone();
    expect(generatePreview).toHaveBeenCalledOnce();
    await act(async () => {
      useAutoStartStore.getState().setEnabled(false);
      finish(true);
    });
    expect(runPreflight).not.toHaveBeenCalled();
    expect(startJob).not.toHaveBeenCalled();
  });

  it('cancels on a brief loss of readiness even if the laser recovers before the next tick', () => {
    const { startJob, partDone } = countingDown(60);
    render(<LaserPanel />);
    partDone();
    expect((screen.getByTestId('stop-button') as HTMLButtonElement).disabled).toBe(false);
    act(() => {
      useMachineStore.setState({ machineStatus: makeMachineStatus({ run_state: 'alarm' }) });
      useMachineStore.setState({ machineStatus: makeMachineStatus({ run_state: 'idle' }) });
    });
    expect(useAutoStartStore.getState().enabled).toBe(false);
    expect(startJob).not.toHaveBeenCalled();
  });

  it.each(['blur', 'cancel', 'profile', 'project', 'modal'])('blocks a pending preflight after %s', async (reason) => {
    const { startJob, partDone, runPreflight } = countingDown(0);
    let finish!: (result: { outcome: string }) => void;
    const pending = new Promise((resolve) => { finish = resolve; });
    runPreflight.mockReturnValue(pending);
    const view = render(<LaserPanel />);
    partDone();
    expect(runPreflight).toHaveBeenCalledOnce();
    await act(async () => {
      if (reason === 'blur') window.dispatchEvent(new Event('blur'));
      if (reason === 'cancel') {
        useAutoStartStore.getState().stop();
        useAutoStartStore.getState().setEnabled(true);
      }
      if (reason === 'profile') useMachineStore.setState({ activeProfileId: 'other' });
      if (reason === 'project') useProjectStore.setState({ project: { ...useProjectStore.getState().project! } });
      if (reason === 'modal') view.container.appendChild(document.createElement('dialog')).setAttribute('open', '');
      finish({ outcome: 'pass' });
    });
    expect(startJob).not.toHaveBeenCalled();
  });

  it('an Emergency Stop, another project or a cleared target ends the run', () => {
    const { startJob, partDone } = countingDown(60);
    render(<LaserPanel />);
    partDone();
    act(() => useMachineStore.setState({ emergencyStopGeneration: useMachineStore.getState().emergencyStopGeneration + 1 }));
    expect(useAutoStartStore.getState()).toMatchObject({ enabled: false, countdown: null });

    act(() => useAutoStartStore.setState({ enabled: true, countdown: { endsAt: Date.now() + 60_000, number: 2, wanted: 5 } }));
    const project = useProjectStore.getState().project!;
    act(() => useProjectStore.setState({
      project: { ...project, metadata: { ...project.metadata, project_id: 'another-project' } },
    }));
    expect(useAutoStartStore.getState()).toMatchObject({ enabled: false, countdown: null });

    act(() => useAutoStartStore.setState({ enabled: true }));
    act(() => useProjectStore.setState({
      project: { ...useProjectStore.getState().project!, production: { parts_done: 1, parts_wanted: 0 } },
    }));
    expect(useAutoStartStore.getState().enabled).toBe(false);
    expect(startJob).not.toHaveBeenCalled();
  });

  it('cannot fire once the Laser panel is gone', () => {
    const { startJob, partDone } = countingDown(60);
    const view = render(<LaserPanel />);
    partDone();
    view.unmount();
    expect(useAutoStartStore.getState()).toMatchObject({ enabled: false, countdown: null });
    expect(startJob).not.toHaveBeenCalled();
  });

  it('a serial that has passed its last number ends the run before any start', async () => {
    const { startJob, runPreflight, partDone } = countingDown(0);
    const project = useProjectStore.getState().project!;
    useProjectStore.setState({
      project: {
        ...project,
        objects: [{
          id: 'code', name: 'Barcode', layer_id: 'l', visible: true, locked: false,
          bounds: { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } },
          data: {
            type: 'barcode', barcode_type: 'code128', data: 'SN-3', width: 10, height: 10,
            variable_text: {
              template: 'SN-{Serial}', mode: 'serial_number',
              source: { csvPath: null, csvData: [], fieldDefaults: {}, current: 3, advanceBy: 1, autoAdvance: true, totalCopies: 1, last: 2 },
            },
          },
        }] as never,
      },
    });
    render(<LaserPanel />);
    partDone();
    await waitFor(() => expect(useAutoStartStore.getState().enabled).toBe(false));
    expect(runPreflight).not.toHaveBeenCalled();
    expect(startJob).not.toHaveBeenCalled();
  });
});

describe('a countdown that began with no Laser panel on screen', () => {
  it('is dropped when the panel appears instead of starting a job', async () => {
    setConnectedWithProject();
    const project = useProjectStore.getState().project!;
    useProjectStore.setState({ project: { ...project, production: { parts_done: 1, parts_wanted: 5 } } });
    const startJob = vi.fn().mockResolvedValue(undefined);
    const runPreflight = vi.fn().mockResolvedValue({ outcome: 'pass', checks: [] });
    useMachineStore.setState({ startJob, runPreflight });
    usePreviewStore.setState({ state: 'current' });
    useAutoStartStore.setState({ enabled: true, countdown: { endsAt: Date.now() - 1000, number: 2, wanted: 5 } });

    render(<LaserPanel />);
    await act(async () => { await new Promise((resolve) => setTimeout(resolve, 300)); });

    expect(useAutoStartStore.getState()).toMatchObject({ enabled: false, countdown: null });
    expect(runPreflight).not.toHaveBeenCalled();
    expect(startJob).not.toHaveBeenCalled();
  });
});

describe('Ruida and offline DSP panel workflow', () => {
  it('unblocks User Origin and Current Position on Ruida, forces laser-off framing, and replaces Save GCode with Save .rd', async () => {
    setConnectedWithProject();
    const ruidaProfile = makeMachineProfile({
      id: 'ruida-1',
      name: 'Ruida 6442S',
      firmware_type: 'ruida',
      laser_on_when_framing: true,
    });
    const exportRuidaRd = vi.fn().mockResolvedValue({ path: '/tmp/job.rd', bytes: 128, layers: 1 });
    useProjectStore.setState({
      project: makeProject({ start_from: 'user_origin', user_origin: null }),
      exportRuidaRd,
    });
    useMachineStore.setState({
      profiles: [ruidaProfile],
      activeProfileId: ruidaProfile.id,
      runtimeControllerModel: 'ruida',
      controllerSelection: { mode: 'known_driver', driver: 'ruida' },
      capabilities: {
        ...grblCapabilities,
        can_set_origin: false,
        reports_absolute_position: false,
        can_manual_fire: false,
        can_adjust_overrides: false,
        supports_rotary: false,
      },
    });

    const { rerender } = render(<LaserPanel />);

    // User Origin is unblocked without host project.user_origin and hides "Set here".
    expect((screen.getByTestId('start-button') as HTMLButtonElement).disabled).toBe(false);
    expect((screen.getByTestId('frame-button') as HTMLButtonElement).disabled).toBe(false);
    expect(screen.queryByText('Set here')).toBeNull();
    expect(screen.getByTestId('start-from-status').textContent).toContain('Ruida controller keypad');

    // Laser-on framing toggle is suppressed because Ruida framing is always laser-off.
    expect(screen.queryByTestId('frame-laser-on-toggle')).toBeNull();

    // Save .rd replaces Save GCode and calls exportRuidaRd.
    expect(screen.queryByTestId('save-gcode-button')).toBeNull();
    const saveRdBtn = screen.getByTestId('save-machine-file-button');
    expect(saveRdBtn.textContent).toBe('Save .rd');
    fireEvent.click(saveRdBtn);
    await waitFor(() => expect(exportRuidaRd).toHaveBeenCalledOnce());

    // Current Position shows honest guidance about controller homing/position.
    act(() => {
      useProjectStore.setState({
        project: makeProject({ start_from: 'current_position', user_origin: null }),
      });
    });
    rerender(<LaserPanel />);
    expect((screen.getByTestId('start-button') as HTMLButtonElement).disabled).toBe(false);
    expect(screen.getByTestId('start-from-status').textContent).toContain('already know its own position');
  });

  it.each([
    ['trocen', 'trocen_ud5', 'Save .ud5', false],
    ['topwisdom', 'topwisdom_out', 'Save .out', false],
    ['hpgl', 'hpgl_plt', 'Save .plt (Experimental)', true],
  ] as const)('exposes offline export button for %s profile even when disconnected', async (firmware, format, label, experimental) => {
    const profile = makeMachineProfile({ id: `prof-${firmware}`, name: firmware, firmware_type: firmware });
    const exportOfflineMachineFile = vi.fn().mockResolvedValue({
      path: `/tmp/out.${format}`,
      format,
      bytes: 64,
      layers: 1,
      warnings: [],
      experimental,
    });
    useProjectStore.setState({
      project: makeProject(),
      exportOfflineMachineFile,
    });
    useMachineStore.setState({
      sessionState: 'disconnected',
      profiles: [profile],
      activeProfileId: profile.id,
      runtimeControllerModel: null,
    });

    render(<LaserPanel />);
    const btn = screen.getByTestId('save-machine-file-button');
    expect(btn.textContent).toBe(label);
    fireEvent.click(btn);
    await waitFor(() => expect(exportOfflineMachineFile).toHaveBeenCalledWith(format));
  });
});

describe('xTool V2 controls in LaserPanel', () => {
  it('shows Lid and Head camera buttons and a Measure thickness prompt on X1 when thickness is unset', () => {
    setConnectedWithProject();
    const captureXToolV2Camera = vi.fn().mockResolvedValue(undefined);
    const x1Profile = makeMachineProfile({ firmware_type: 'xtool_v2', xtool_v2_model: 'x1' });
    const project = useProjectStore.getState().project!;
    useProjectStore.setState({ project: { ...project, material_height_mm: null } });
    useMachineStore.setState({
      profiles: [x1Profile],
      activeProfileId: x1Profile.id,
      runtimeControllerModel: 'xtool_v2',
      captureXToolV2Camera,
    });

    render(<LaserPanel />);
    expect(screen.getByTestId('xtool-v2-measure-button')).toBeTruthy();
    expect(screen.getByTestId('xtool-v2-thickness-prompt')).toBeTruthy();
    fireEvent.click(screen.getByTestId('xtool-v2-camera-button'));
    expect(captureXToolV2Camera).toHaveBeenCalledWith('x1_lid');
    fireEvent.click(screen.getByTestId('xtool-v2-camera-head-button'));
    expect(captureXToolV2Camera).toHaveBeenCalledWith('x1_head');
  });

  it.each(['p2', 'p2s'])('hides Frame and Measure on xTool V2 %s', (model) => {
    setConnectedWithProject();
    const p2sProfile = makeMachineProfile({ firmware_type: 'xtool_v2', xtool_v2_model: model });
    useMachineStore.setState({
      profiles: [p2sProfile],
      activeProfileId: p2sProfile.id,
      runtimeControllerModel: 'xtool_v2',
      capabilities: {
        ...grblCapabilities,
        can_frame: false,
      },
    });

    render(<LaserPanel />);
    expect(screen.queryByTestId('frame-button')).toBeNull();
    expect(screen.queryByTestId('xtool-v2-measure-button')).toBeNull();
  });
});

describe('Aliencell Wi-Fi camera snapshot button', () => {
  it('shows the camera snapshot button and safety notice when connected to Aliencell Wi-Fi and hides it on GRBL', () => {
    setConnectedWithProject();
    const captureAliencellCamera = vi.fn().mockResolvedValue(undefined);
    useMachineStore.setState({
      runtimeControllerModel: 'grbl',
      captureAliencellCamera,
    });
    const { rerender } = render(<LaserPanel />);
    expect(screen.queryByTestId('aliencell-camera-button')).toBeNull();
    expect(screen.queryByTestId('aliencell-wifi-panel-safety-notice')).toBeNull();

    act(() => {
      useMachineStore.setState({
        runtimeControllerModel: 'aliencell_wifi',
        captureAliencellCamera,
      });
    });
    rerender(<LaserPanel />);
    expect(screen.getByTestId('aliencell-wifi-panel-safety-notice')).toBeTruthy();
    const button = screen.getByTestId('aliencell-camera-button');
    fireEvent.click(button);
    expect(captureAliencellCamera).toHaveBeenCalledTimes(1);
  });
});

describe('Galvo live-framing non-modal canvas hint', () => {
  it('shows the live-framing canvas hint during active JCZ continuous framing', () => {
    setConnectedWithProject();
    const jczProfile = makeMachineProfile({
      id: 'jcz-live-hint',
      firmware_type: 'jcz',
      frame_continuously: true,
      galvo: {
        field_width_mm: 110,
        field_height_mm: 110,
        swap_xy: false,
        flip_x: false,
        flip_y: false,
        sources: [
          {
            id: 'fiber',
            name: 'Fiber',
            kind: 'fiber',
            max_power_percent: 100,
            frequency_khz_min: 20,
            frequency_khz_max: 100,
            default_frequency_khz: 30,
            pulse_widths_ns: [],
          },
        ],
      },
    });
    useMachineStore.setState({
      profiles: [jczProfile],
      activeProfileId: jczProfile.id,
      runtimeControllerModel: 'jcz_lmc',
      sessionState: 'running',
      jobProgress: makeJobProgress({
        state: 'running',
        continuous_frame: { id: 'live-jcz-1', finishing: false },
      }),
    });

    render(<LaserPanel />);
    expect(screen.getByTestId('galvo-live-frame-hint').textContent).toBe(
      'Framing live — move, scale, or rotate on the canvas to adjust.',
    );
  });

  it('shows Crosshair quick-frame button strictly for galvo profiles and toggles framing cleanly', async () => {
    // Non-galvo (GRBL): Crosshair button must not appear.
    setConnectedWithProject();
    render(<LaserPanel />);
    expect(screen.queryByTestId('galvo-crosshair-frame-button')).toBeNull();
    cleanup();

    // Connected JCZ galvo without artwork -> targets field_center.
    setConnectedWithProject();
    const jczProfile = makeMachineProfile({
      id: 'jcz-crosshair',
      firmware_type: 'jcz',
      frame_continuously: true,
      galvo: {
        field_width_mm: 110,
        field_height_mm: 110,
        swap_xy: false,
        flip_x: false,
        flip_y: false,
        sources: [],
      },
    });
    const jczCrossProgress = makeJobProgress({
      state: 'running',
      continuous_frame: { id: 'cross-jcz-1', finishing: false },
    });
    vi.mocked(machineService.galvoFrameCenterCrosshair).mockResolvedValueOnce(jczCrossProgress);
    useMachineStore.setState({
      profiles: [jczProfile],
      activeProfileId: jczProfile.id,
      runtimeControllerModel: 'jcz_lmc',
      sessionState: 'ready',
      capabilities: { ...grblCapabilities, can_frame: true },
    });

    render(<LaserPanel />);
    const crossBtn = screen.getByTestId('galvo-crosshair-frame-button');
    fireEvent.click(crossBtn);
    await waitFor(() => {
      expect(machineService.galvoFrameCenterCrosshair).toHaveBeenCalledWith('field_center');
    });

    // Finish Framing stops it cleanly.
    const finishBtn = screen.getByTestId('frame-button');
    fireEvent.click(finishBtn);
    await waitFor(() => {
      expect(machineService.finishFraming).toHaveBeenCalledWith('cross-jcz-1');
    });
    cleanup();

    // Connected BSL galvo with artwork -> targets job_center and stops via emergencyStop.
    setConnectedWithProject();
    useProjectStore.setState({
      project: makeProject({
        layers: [{ id: 'l1', name: 'Cut', enabled: true, is_tool_layer: false, order_index: 0, visible: true, color_tag: '#000', fill_opacity: 1, entries: [], global_passes: 1, focus_step_mm: 0 } as never],
        objects: [
          {
            id: 'o1',
            name: 'Square',
            layer_id: 'l1',
            visible: true,
            locked: false,
            bounds: { min: { x: 20, y: 20 }, max: { x: 40, y: 40 } },
            data: { type: 'shape', kind: 'rectangle', width: 20, height: 20, corner_radius: 0 },
          } as never,
        ],
      }),
    });
    useMachineStore.setState({
      runtimeControllerModel: 'bsl',
      capabilities: { ...grblCapabilities, can_frame: false, can_run_job: true },
      jobProgress: null,
    });
    useBslProfile();
    vi.mocked(machineService.galvoFrameCenterCrosshair).mockResolvedValueOnce(null);

    render(<LaserPanel />);
    const bslCrossBtn = screen.getByTestId('galvo-crosshair-frame-button');
    fireEvent.click(bslCrossBtn);
    await waitFor(() => {
      expect(machineService.galvoFrameCenterCrosshair).toHaveBeenCalledWith('job_center');
    });

    // The frame outlives a collapsed panel.
    cleanup();
    render(<LaserPanel />);
    expect(useMachineStore.getState().bslFrame?.pointer).toBe('crosshair');
    fireEvent.click(screen.getByTestId('galvo-crosshair-frame-button'));
    await waitFor(() => {
      expect(machineService.emergencyStop).toHaveBeenCalled();
    });
  });
});

describe('Galvo multi-lens quick selector in LaserPanel', () => {
  const jczWithLenses = makeMachineProfile({
    id: 'jcz-lenses',
    firmware_type: 'jcz',
    bed_width_mm: 110,
    bed_height_mm: 110,
    galvo: {
      field_width_mm: 110,
      field_height_mm: 110,
      swap_xy: false,
      flip_x: false,
      flip_y: false,
      sources: [],
      active_lens_slot_id: 'slot-110',
      lens_slots: [
        {
          id: 'slot-110',
          name: '110 mm F-Theta lens',
          focal_length_mm: 110,
          field_width_mm: 110,
          field_height_mm: 110,
          swap_xy: false,
          flip_x: false,
          flip_y: false,
          pointer_offset_mm: [0, 0],
          pointer_scale_pct: [100, 100],
        },
        {
          id: 'slot-300',
          name: '300 mm F-Theta lens',
          focal_length_mm: 300,
          field_width_mm: 300,
          field_height_mm: 300,
          swap_xy: false,
          flip_x: false,
          flip_y: false,
          pointer_offset_mm: [0, 0],
          pointer_scale_pct: [100, 100],
        },
      ],
    },
  });

  it('keeps the BSL rotary centerline stoppable after its null response', async () => {
    setConnectedWithProject();
    useBslProfile();
    useMachineStore.setState({
      runtimeControllerModel: 'bsl',
      profiles: useMachineStore.getState().profiles.map((p) => ({ ...p, rotary_enabled: true })),
    });
    render(<LaserPanel />);
    fireEvent.click(screen.getByTestId('galvo-rotary-frame-centerline'));
    await waitFor(() => expect(machineService.frameGalvoRotaryCenterline).toHaveBeenCalled());
    expect(useMachineStore.getState().bslFrame?.pointer).toBe('rotary');
    fireEvent.click(screen.getByTestId('galvo-rotary-frame-centerline'));
    await waitFor(() => expect(machineService.emergencyStop).toHaveBeenCalled());
    expect(useMachineStore.getState().bslFrame).toBeNull();
  });

  it('ignores a delayed JCZ crosshair reply after emergency stop', async () => {
    setConnectedWithProject();
    useMachineStore.setState({
      runtimeControllerModel: 'jcz_lmc', profiles: [jczWithLenses], activeProfileId: jczWithLenses.id,
    });
    let confirm!: (value: ReturnType<typeof makeJobProgress>) => void;
    vi.mocked(machineService.galvoFrameCenterCrosshair)
      .mockImplementationOnce(() => new Promise((resolve) => { confirm = resolve; }));
    render(<LaserPanel />);
    fireEvent.click(screen.getByTestId('galvo-crosshair-frame-button'));
    await act(async () => { await useMachineStore.getState().emergencyStop(); });
    await act(async () => {
      confirm(makeJobProgress({ state: 'running', continuous_frame: { id: 'late', finishing: false } }));
    });
    expect(useMachineStore.getState().jobProgress).toBeNull();
  });

  it('requires disconnect for JCZ lens changes and hides on non-galvo profiles', async () => {
    setConnectedWithProject();
    const loadProfiles = vi.fn().mockResolvedValue(undefined);
    useMachineStore.setState({
      profiles: [jczWithLenses],
      activeProfileId: jczWithLenses.id,
      runtimeControllerModel: 'jcz_lmc',
      loadProfiles,
    });
    vi.mocked(machineService.selectGalvoLensSlot).mockResolvedValueOnce(jczWithLenses);

    const { rerender } = render(<LaserPanel />);
    expect(screen.getByTestId('galvo-lens-quick-selector')).toBeTruthy();
    expect((screen.getByRole('combobox', { name: 'Lens' }) as HTMLButtonElement).disabled).toBe(true);
    act(() => { useMachineStore.setState({ sessionState: 'disconnected', runtimeControllerModel: null }); });

    await act(async () => {
      await chooseOptionByValue('Lens', 'slot-300');
    });
    expect(machineService.selectGalvoLensSlot).toHaveBeenCalledWith('jcz-lenses', 'slot-300');
    expect(loadProfiles).toHaveBeenCalledTimes(1);
    expect((screen.getByRole('combobox', { name: 'Lens' }) as HTMLButtonElement).disabled).toBe(
      false,
    );

    // Hides on non-galvo profiles
    const grbl = makeMachineProfile({ id: 'grbl-1', firmware_type: 'grbl' });
    act(() => {
      useMachineStore.setState({
        profiles: [grbl],
        activeProfileId: grbl.id,
        runtimeControllerModel: 'grbl',
      });
    });
    rerender(<LaserPanel />);
    expect(screen.queryByTestId('galvo-lens-quick-selector')).toBeNull();
  });

  it('disables the quick lens selector while a job or framing is active', () => {
    setConnectedWithProject();
    useMachineStore.setState({
      profiles: [jczWithLenses],
      activeProfileId: jczWithLenses.id,
      runtimeControllerModel: 'jcz_lmc',
      sessionState: 'running',
      jobProgress: makeJobProgress({ state: 'running' }),
    });

    render(<LaserPanel />);
    const combo = screen.getByRole('combobox', { name: 'Lens' }) as HTMLButtonElement;
    expect(combo.disabled).toBe(true);
  });
});
