import '@testing-library/jest-dom/vitest';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { invoke } from '../../../services/invoke';
import { MovePanel } from '../MovePanel';
import { useMachineStore } from '../../../stores/machineStore';
import { useProjectStore } from '../../../stores/projectStore';
import { useUiStore } from '../../../stores/uiStore';
import { useNotificationStore } from '../../../stores/notificationStore';
import { useAppStore } from '../../../stores/appStore';
import { machineService } from '../../../services/machineService';
import {
  makeMachineProfile,
  makeMachineStatus,
  makeJobProgress,
  makeProject,
} from '../../../test-utils/projectFixtures';

vi.mock('../../../services/invoke', async (importOriginal) => ({
  ...await importOriginal<typeof import('../../../services/invoke')>(),
  invoke: vi.fn().mockResolvedValue(undefined),
}));

vi.mock('../../../services/machineService', () => ({
  machineService: {
    getMachineProfiles: vi.fn().mockResolvedValue([]),
    getMachineStatus: vi.fn().mockResolvedValue({
      run_state: 'idle',
      machine_position: { x: 0, y: 0, z: 0 },
      work_position: { x: 0, y: 0, z: 0 },
      feed_rate: 0,
      spindle_speed: 0,
      feed_override: 100,
      spindle_override: 100,
      rapid_override: 100,
      pin_states: '',
    }),
    getMachineCoordinatesValid: vi.fn().mockResolvedValue(false),
    getSessionState: vi.fn().mockResolvedValue('ready'),
    home: vi.fn().mockResolvedValue(undefined),
    unlock: vi.fn().mockResolvedValue(undefined),
    probeAutofocus: vi.fn().mockResolvedValue(undefined),
    getSavedPositions: vi.fn().mockResolvedValue([]),
    savePosition: vi.fn().mockResolvedValue([]),
    deleteSavedPosition: vi.fn().mockResolvedValue([]),
    moveLaserTo: vi.fn().mockResolvedValue(undefined),
    moveLaserToProjectPoint: vi.fn().mockResolvedValue(undefined),
    moveLaserToMachine: vi.fn().mockResolvedValue(undefined),
    returnToHomedXY: vi.fn().mockResolvedValue(undefined),
    jog: vi.fn().mockResolvedValue('step-token'),
    jogCancel: vi.fn().mockResolvedValue(undefined),
    setWorkOrigin: vi.fn().mockResolvedValue([10, 20]),
    resetWorkOrigin: vi.fn().mockResolvedValue(undefined),
    laserFireStart: vi.fn().mockResolvedValue({
      token: 'fire-token',
      power_percent: 1,
      s_value: 10,
      keepalive_interval_ms: 250,
      max_duration_ms: 10000,
    }),
    laserFireKeepalive: vi.fn().mockResolvedValue(undefined),
    laserFireStop: vi.fn().mockResolvedValue(undefined),
    setFeedOverride: vi.fn().mockResolvedValue(undefined),
    setSpindleOverride: vi.fn().mockResolvedValue(undefined),
  },
}));

vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn().mockReturnValue(new Promise(() => {})),
}));

const initialMachineState = useMachineStore.getState();
const initialProjectState = useProjectStore.getState();
const initialUiState = useUiStore.getState();
const initialNotificationState = useNotificationStore.getState();
const initialAppState = useAppStore.getState();

// A finite jog keeps rechecking the status for a moment after its test ends. Ignore it from
// then on, or it overwrites the status the next test has just set.
let endTest = () => {};

beforeEach(() => {
  const own = { running: true };
  endTest = () => { own.running = false; };
  useMachineStore.setState({
    loadProfiles: vi.fn().mockResolvedValue(undefined),
    refreshStatus: async () => { if (own.running) await initialMachineState.refreshStatus(); },
  });
});

afterEach(() => {
  endTest();
  cleanup();
  vi.clearAllMocks();
  useMachineStore.setState(initialMachineState, true);
  useProjectStore.setState(initialProjectState, true);
  useUiStore.setState(initialUiState, true);
  useNotificationStore.setState(initialNotificationState, true);
  useAppStore.setState(initialAppState, true);
});

function connectMachine() {
  useMachineStore.setState({
    sessionState: 'ready',
    machineStatus: makeMachineStatus({
      run_state: 'idle',
      work_position: { x: 12, y: 34, z: 0 },
    }),
    machineCoordinatesValid: false,
    // Mirrors what loadRuntimeCapabilities stores after a GRBL connect.
    capabilities: {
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
    },
    profiles: [makeMachineProfile()],
    activeProfileId: 'profile-1',
  });
}

describe('MovePanel', () => {
  it('keeps motion blocked after an output-off acknowledgement until the accessory clears', async () => {
    connectMachine();
    const enabled = makeMachineStatus({ run_state: 'idle', spindle_speed: 0, spindle_enabled: true });
    useMachineStore.setState({ machineStatus: enabled });
    render(<MovePanel />);
    expect(screen.getByRole('button', { name: 'Home' })).toBeDisabled();
    const off = screen.getByRole('button', { name: /M5 S0/ });
    await act(async () => fireEvent.click(off));
    expect(invoke).toHaveBeenCalledWith('request_output_off');
    expect(screen.getByTestId('move-output-unconfirmed')).toBeInTheDocument();
    expect(machineService.home).not.toHaveBeenCalled();
    act(() => useMachineStore.setState({ machineStatus: { ...enabled, spindle_enabled: false } }));
    expect(screen.queryByRole('button', { name: /M5 S0/ })).toBeNull();
    expect(screen.getByRole('button', { name: 'Home' })).toBeEnabled();
    expect(machineService.jog).not.toHaveBeenCalled();
  });

  it.each([
    { run_state: 'run' as const },
    { spindle_speed: 1 },
    { invalid_spindle_speed: true },
  ])('does not offer idle recovery for %o', async status => {
    connectMachine();
    useMachineStore.setState({
      machineStatus: makeMachineStatus({ run_state: 'idle', spindle_speed: 0, spindle_enabled: true, ...status }),
    });
    render(<MovePanel />);
    await waitFor(() => expect(machineService.getSavedPositions).toHaveBeenCalled());
    expect(screen.queryByRole('button', { name: /M5 S0/ })).toBeNull();
  });

  describe('autofocus on a laser with a focus pin', () => {
    const HINT = 'Beta. Put the focus pin over the material first.';
    const button = () => screen.queryByRole('button', { name: 'Autofocus' }) as HTMLButtonElement | null;

    async function renderWith(preset_id: string | null, status = makeMachineStatus({ run_state: 'idle' })) {
      connectMachine();
      useMachineStore.setState({ profiles: [makeMachineProfile({ preset_id })], machineStatus: status });
      render(<MovePanel />);
      await waitFor(() => expect(machineService.getSavedPositions).toHaveBeenCalled());
    }

    it('is shown as experimental, with what to do first', async () => {
      await renderWith('twotrees_ts2_20w');
      expect(button()).toBeEnabled();
      expect(screen.getByText(HINT)).toBeInTheDocument();
    });

    it('is not shown for other lasers', async () => {
      await renderWith('twotrees_ts2_40w');
      expect(button()).toBeNull();
      expect(screen.queryByText(HINT)).toBeNull();
    });

    it('waits for an idle laser', async () => {
      await renderWith('twotrees_ts2_20w', makeMachineStatus({ run_state: 'jog' }));
      expect(button()).toBeDisabled();
    });

    it('stays busy until the laser is done', async () => {
      let finish = () => {};
      vi.mocked(machineService.probeAutofocus).mockImplementationOnce(
        () => new Promise<void>((resolve) => { finish = resolve; }),
      );
      await renderWith('twotrees_ts2_20w');
      fireEvent.click(button()!);
      await waitFor(() => expect(button()).toHaveAttribute('aria-busy', 'true'));
      await act(async () => finish());
      await waitFor(() => expect(button()).toBeEnabled());
      expect(machineService.probeAutofocus).toHaveBeenCalledTimes(1);
    });

    it('says what the laser answered when it fails', async () => {
      vi.mocked(machineService.probeAutofocus).mockRejectedValueOnce(
        '[autofocus_failed] Autofocus did not finish. The laser answered ALARM:8.',
      );
      await renderWith('twotrees_ts2_20w');
      fireEvent.click(button()!);
      await waitFor(() => expect(useNotificationStore.getState().notifications.map((n) => n.message))
        .toContain('Autofocus did not finish. The laser answered ALARM:8.'));
      expect(button()).toBeEnabled();
    });
  });

  it('lets users clear and replace the move feed rate without storing an empty value as zero', async () => {
    useUiStore.setState({ moveWindowJogFeedRateMmMin: 1000 });
    render(<MovePanel />);
    await waitFor(() => expect(machineService.getSavedPositions).toHaveBeenCalled());
    const input = screen.getByRole('spinbutton', { name: 'Feed (mm/min)' }) as HTMLInputElement;
    for (const value of ['100', '10', '1', '']) {
      fireEvent.change(input, { target: { value } });
      expect(input.value).toBe(value);
    }
    expect(useUiStore.getState().moveWindowJogFeedRateMmMin).toBe(1);
    fireEvent.change(input, { target: { value: '2500' } });
    expect(useUiStore.getState().moveWindowJogFeedRateMmMin).toBe(2500);
    fireEvent.change(input, { target: { value: '' } });
    expect(useUiStore.getState().moveWindowJogFeedRateMmMin).toBe(2500);
    fireEvent.blur(input);
    expect(input.value).toBe('2500');
  });

  it('renders without an open project and does not show object movement controls', async () => {
    render(<MovePanel />);

    await waitFor(() => {
      expect(machineService.getSavedPositions).toHaveBeenCalled();
    });
    expect(screen.getByTestId('move-machine-state').textContent).toBe('Machine disconnected');
    expect(screen.queryByRole('button', { name: 'TL' })).toBeNull();
  });

  it('can preview connected UI without a backend connection', async () => {
    render(<MovePanel />);

    fireEvent.click(screen.getByRole('checkbox', { name: /Preview connected UI/ }));

    await waitFor(() => {
      expect(useMachineStore.getState().connectionPreview).toBe(true);
      expect(screen.getByTestId('move-machine-state').textContent).toBe('Idle');
      expect(screen.queryByTestId('move-banner-disconnected')).toBeNull();
    });
    expect((screen.getByTestId('goto-button') as HTMLButtonElement).disabled).toBe(false);
  });

  it('sends Go through the machine move command using the shared feed rate', async () => {
    connectMachine();
    useUiStore.setState({ moveWindowJogFeedRateMmMin: 1500 });

    render(<MovePanel />);
    fireEvent.click(screen.getByTestId('goto-button'));

    await waitFor(() => {
      expect(machineService.moveLaserTo).toHaveBeenCalledWith(12, 34, 1500, null);
    });
  });

  it('homes from the machine-positioning header when ready', async () => {
    connectMachine();

    render(<MovePanel />);
    fireEvent.click(screen.getByRole('button', { name: 'Home' }));

    await waitFor(() => {
      expect(machineService.home).toHaveBeenCalled();
    });
  });

  it('shows active limits separately from other inputs during an alarm', async () => {
    connectMachine();
    useMachineStore.setState({
      sessionState: 'alarm',
      machineStatus: makeMachineStatus({ run_state: 'alarm', run_substate: 1, pin_states: 'XZDPHRSQ' }),
    });
    render(<MovePanel />);
    await waitFor(() => expect(machineService.getSavedPositions).toHaveBeenCalled());
    const banner = screen.getByTestId('move-banner-alarm');
    expect(banner.textContent).toContain('A limit switch triggered');
    expect(banner.textContent).toContain('Active limit switches (X, Z)');
    expect(banner.textContent).toContain('Active inputs (D · Door, P · Probe, H · Hold, R · Reset, S · Cycle start, Q)');
    expect(banner.textContent).not.toContain('Unlock');
  });

  it('shows the soft limit explanation and unlock hint without requiring homing', async () => {
    connectMachine();
    useMachineStore.setState({
      sessionState: 'alarm',
      machineStatus: makeMachineStatus({ run_state: 'alarm', run_substate: 2, pin_states: '' }),
    });
    render(<MovePanel />);
    await waitFor(() => expect(machineService.getSavedPositions).toHaveBeenCalled());
    const banner = screen.getByTestId('move-banner-alarm');
    expect(banner.textContent).toContain('The move exceeds the travel limits');
    expect(banner.textContent).toContain('Unlock to continue.');
    expect(banner.textContent).not.toContain('home the machine');
  });

  it('allows Home from the startup alarm without unlocking or enabling ordinary moves', async () => {
    connectMachine();
    useMachineStore.setState({
      sessionState: 'alarm',
      machineStatus: makeMachineStatus({ run_state: 'alarm' }),
    });
    render(<MovePanel />);
    await waitFor(() => expect(machineService.getSavedPositions).toHaveBeenCalled());

    expect((screen.getByRole('button', { name: 'Home' }) as HTMLButtonElement).disabled).toBe(false);
    expect((screen.getByTestId('goto-button') as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(screen.getByRole('button', { name: 'Home' }));
    await waitFor(() => expect(machineService.home).toHaveBeenCalledOnce());
    expect(machineService.unlock).not.toHaveBeenCalled();
  });

  it.each(['home', 'jog', 'run', 'hold', 'door', 'check', 'sleep'] as const)(
    'keeps Home disabled while the controller reports %s, even if the session is still alarmed',
    async (run_state) => {
      connectMachine();
      useMachineStore.setState({ sessionState: 'alarm', machineStatus: makeMachineStatus({ run_state }) });
      render(<MovePanel />);
      await waitFor(() => expect(machineService.getSavedPositions).toHaveBeenCalled());
      expect((screen.getByRole('button', { name: 'Home' }) as HTMLButtonElement).disabled).toBe(true);
    },
  );

  it.each(['preparing', 'ready_to_run', 'running', 'paused'] as const)(
    'keeps Home disabled for a %s job even when the controller reports an alarm',
    async (state) => {
      connectMachine();
      useMachineStore.setState({
        sessionState: 'alarm',
        machineStatus: makeMachineStatus({ run_state: 'alarm' }),
        jobProgress: makeJobProgress({ state }),
      });
      render(<MovePanel />);
      await waitFor(() => expect(machineService.getSavedPositions).toHaveBeenCalled());
      expect((screen.getByRole('button', { name: 'Home' }) as HTMLButtonElement).disabled).toBe(true);
    },
  );

  it.each(['unsupported', 'rotary', 'recovery'])(
    'keeps Home disabled for an %s configuration in alarm',
    async (reason) => {
      connectMachine();
      useMachineStore.setState({
        sessionState: reason === 'recovery' ? 'error' : 'alarm',
        machineStatus: makeMachineStatus({ run_state: 'alarm' }),
        capabilities: { ...useMachineStore.getState().capabilities!, can_home: reason !== 'unsupported' },
        profiles: [makeMachineProfile({ rotary_enabled: reason === 'rotary' })],
      });
      render(<MovePanel />);
      await waitFor(() => expect(machineService.getSavedPositions).toHaveBeenCalled());
      expect((screen.getByRole('button', { name: 'Home' }) as HTMLButtonElement).disabled).toBe(true);
    },
  );

  it('requires current-session homing before returning to homed XY', async () => {
    connectMachine();

    render(<MovePanel />);

    await waitFor(() => {
      expect(machineService.getSavedPositions).toHaveBeenCalled();
    });
    expect(screen.getByText(/Position not homed/)).toBeDefined();
    expect((screen.getByTestId('goto-machine-zero-button') as HTMLButtonElement).disabled).toBe(
      true,
    );
    expect(machineService.moveLaserToMachine).not.toHaveBeenCalled();
    expect(machineService.returnToHomedXY).not.toHaveBeenCalled();
  });

  it('shows the Ruida home and top-left distances without changing the controller', async () => {
    connectMachine();
    useMachineStore.setState({
      machineStatus: makeMachineStatus({ machine_position: { x: 125, y: 90, z: 0 }, work_position: { x: 125, y: 90, z: 0 } }),
      profiles: [makeMachineProfile({ firmware_type: 'ruida', origin: 'top_right', bed_width_mm: 700 })],
    });
    render(<MovePanel />);
    const picker = await screen.findByRole('radio', { name: 'Bed top left' });
    expect(screen.getByText('125.00')).toBeDefined();
    fireEvent.click(picker);
    expect(screen.getByText('575.00')).toBeDefined();
    expect(machineService.moveLaserToMachine).not.toHaveBeenCalled();
  });

  it('returns to the backend homing endpoint without supplying zero or Z coordinates', async () => {
    connectMachine();
    useMachineStore.setState({
      machineCoordinatesValid: true,
      machineStatus: makeMachineStatus({ machine_position: { x: -150, y: -80, z: -5 } }),
      profiles: [makeMachineProfile({ supports_z_moves: true })],
    });
    useUiStore.setState({ moveWindowJogFeedRateMmMin: 1500 });

    render(<MovePanel />);
    // The help moved from a native title to the app tooltip.
    fireEvent.focus(screen.getByRole('button', { name: 'Return to Homed XY' }));
    expect(screen.getByRole('tooltip').textContent).toBe(
      'Returns X/Y to the position reported after homing. Leaves Z unchanged.',
    );
    fireEvent.click(screen.getByTestId('goto-machine-zero-button'));

    await waitFor(() => {
      expect(machineService.returnToHomedXY).toHaveBeenCalledWith(1500);
    });
    expect(machineService.moveLaserToMachine).not.toHaveBeenCalled();
  });

  it('shows a rejected return without a moving notification', async () => {
    connectMachine();
    useMachineStore.setState({ machineCoordinatesValid: true });
    vi.mocked(machineService.returnToHomedXY).mockRejectedValueOnce('Home the machine again');
    render(<MovePanel />);
    fireEvent.click(screen.getByTestId('goto-machine-zero-button'));
    await waitFor(() =>
      expect(useNotificationStore.getState().notifications).toEqual(
        expect.arrayContaining([
          expect.objectContaining({
            message: 'Operation failed: Home the machine again',
            type: 'error',
          }),
        ]),
      ),
    );
    expect(
      useNotificationStore
        .getState()
        .notifications.some((n) => n.message === 'Returning to homed XY'),
    ).toBe(false);
  });

  it('unlocks from the machine-positioning header when alarm locked', async () => {
    connectMachine();
    useMachineStore.setState({
      sessionState: 'alarm',
      machineStatus: makeMachineStatus({ run_state: 'alarm' }),
    });

    render(<MovePanel />);
    fireEvent.click(screen.getByRole('button', { name: 'Unlock' }));

    await waitFor(() => {
      expect(machineService.unlock).toHaveBeenCalled();
    });
  });

  it('converts Go coordinates from display units to millimeters', async () => {
    connectMachine();
    useMachineStore.setState({
      machineStatus: makeMachineStatus({
        run_state: 'idle',
        work_position: { x: 25.4, y: 50.8, z: 0 },
      }),
    });
    useAppStore.setState({
      settings: { display_unit: 'inches', speed_time_unit: 'minutes' } as never,
    });
    useUiStore.setState({ moveWindowJogFeedRateMmMin: 1500 });

    render(<MovePanel />);
    fireEvent.change(screen.getByLabelText('X (in)'), { target: { value: '3' } });
    fireEvent.click(screen.getByTestId('goto-button'));

    await waitFor(() => {
      expect(machineService.moveLaserTo).toHaveBeenCalled();
    });
    const calls = vi.mocked(machineService.moveLaserTo).mock.calls;
    const [x, y, feedRate, z] = calls[calls.length - 1] ?? [];
    expect(x).toBeCloseTo(76.2);
    expect(y).toBeCloseTo(50.8);
    expect(feedRate).toBe(1500);
    expect(z).toBeNull();
  });

  it('preserves edited Go coordinates while machine position polling updates', async () => {
    connectMachine();
    render(<MovePanel />);

    const xInput = screen.getByLabelText('X (mm)') as HTMLInputElement;
    await waitFor(() => expect(xInput.value).toBe('12'));
    fireEvent.change(xInput, { target: { value: '99' } });

    act(() => {
      useMachineStore.setState({
        machineStatus: makeMachineStatus({
          run_state: 'idle',
          work_position: { x: 13, y: 35, z: 0 },
        }),
      });
    });

    expect(xInput.value).toBe('99');
  });

  it('shows the Go toast coordinates in display units', async () => {
    connectMachine();
    useMachineStore.setState({
      machineStatus: makeMachineStatus({
        run_state: 'idle',
        work_position: { x: 25.4, y: 50.8, z: 0 },
      }),
    });
    useAppStore.setState({
      settings: { display_unit: 'inches', speed_time_unit: 'minutes' } as never,
    });

    render(<MovePanel />);
    fireEvent.click(screen.getByTestId('goto-button'));

    await waitFor(() => {
      expect(machineService.moveLaserTo).toHaveBeenCalled();
    });
    await waitFor(() => {
      const messages = useNotificationStore.getState().notifications.map((n) => n.message);
      // 25.4 mm -> 1 in, 50.8 mm -> 2 in; raw mm would render as (25.4, 50.8)
      expect(messages.some((m) => m.includes('(1, 2)'))).toBe(true);
    });
  });

  it.each([1, 10, 100])('keeps a held %i mm step finite until release', async (step) => {
    connectMachine();
    useUiStore.setState({ moveWindowJogFeedRateMmMin: 1500 });
    render(<MovePanel />);
    fireEvent.click(screen.getByRole('radio', { name: String(step) }));
    const up = screen.getByRole('button', { name: 'Jog Up' });
    fireEvent.pointerDown(up, { pointerId: 1 });
    await act(async () => { await new Promise((resolve) => setTimeout(resolve, 350)); });
    expect(machineService.jog).not.toHaveBeenCalled();
    fireEvent.pointerUp(up, { pointerId: 1 });
    expect(machineService.jog).toHaveBeenCalledExactlyOnceWith(0, step, 1500, null);
    expect(machineService.jogCancel).not.toHaveBeenCalled();
    await waitFor(() => expect(up).toBeEnabled());
  });

  it('drops a short continuous press and restores the last finite step', async () => {
    connectMachine();
    useUiStore.setState({ moveWindowJogDistanceMm: 10 });
    render(<MovePanel />);
    const continuous = screen.getByRole('radio', { name: 'Continuous jog' });
    fireEvent.click(continuous);
    expect(continuous).toHaveAttribute('aria-checked', 'true');
    expect(useUiStore.getState().moveWindowJogDistanceMm).toBe(10);
    const up = screen.getByRole('button', { name: 'Jog Up' });
    fireEvent.pointerDown(up, { pointerId: 1 });
    fireEvent.pointerUp(up, { pointerId: 1 });
    await act(async () => { await new Promise((resolve) => setTimeout(resolve, 350)); });
    expect(machineService.jog).not.toHaveBeenCalled();
    expect(machineService.jogCancel).not.toHaveBeenCalled();
    expect(screen.getByRole('radio', { name: '10' })).toHaveAttribute('aria-checked', 'true');
  });

  it('keeps a held continuous jog running while the machine reports Jog', async () => {
    connectMachine();
    render(<MovePanel />);
    const up = await screen.findByRole('button', { name: 'Jog Up' });
    fireEvent.click(screen.getByRole('radio', { name: 'Continuous jog' }));
    fireEvent.pointerDown(up, { pointerId: 1 });
    await waitFor(() => {
      expect(machineService.jog).toHaveBeenCalledWith(0, 2, expect.any(Number), null, true, undefined);
    }, { timeout: 2000 });
    // The controller now reports the jog in progress.
    act(() => {
      useMachineStore.setState({ machineStatus: makeMachineStatus({ run_state: 'jog' }) });
    });
    await waitFor(() =>
      expect(machineService.jog).toHaveBeenCalledWith(0, 2, expect.any(Number), null, true, 'step-token'),
    );
    expect(machineService.jogCancel).not.toHaveBeenCalled();
    expect((up as HTMLButtonElement).disabled).toBe(false);
    fireEvent.pointerUp(up, { pointerId: 1 });
    await waitFor(() => {
      expect(machineService.jogCancel).toHaveBeenCalledTimes(1);
      expect(screen.getByRole('radio', { name: 'Continuous jog' })).toHaveAttribute('aria-checked', 'false');
    });
  });

  it('switching back to a numeric step cancels a pending continuous press', async () => {
    connectMachine();
    render(<MovePanel />);
    fireEvent.click(screen.getByRole('radio', { name: 'Continuous jog' }));
    const up = screen.getByRole('button', { name: 'Jog Up' });
    fireEvent.pointerDown(up, { pointerId: 1 });
    fireEvent.click(screen.getByRole('radio', { name: '1' }));
    await act(async () => { await new Promise((resolve) => setTimeout(resolve, 350)); });
    fireEvent.pointerUp(up, { pointerId: 1 });
    expect(machineService.jog).not.toHaveBeenCalled();
    expect(screen.getByRole('radio', { name: '1' })).toHaveAttribute('aria-checked', 'true');
  });

  it.each(['blur', 'pointercancel', 'unmount'])('stops continuous motion on %s', async (end) => {
    connectMachine();
    const { unmount } = render(<MovePanel />);
    fireEvent.click(screen.getByRole('radio', { name: 'Continuous jog' }));
    const up = screen.getByRole('button', { name: 'Jog Up' });
    fireEvent.pointerDown(up, { pointerId: 1 });
    await waitFor(() => expect(machineService.jog).toHaveBeenCalled());
    const calls = vi.mocked(machineService.jog).mock.calls.length;
    if (end === 'unmount') unmount();
    else fireEvent(window, new Event(end));
    fireEvent.pointerUp(window, { pointerId: 1 });
    expect(machineService.jogCancel).toHaveBeenCalledTimes(1);
    await act(async () => { await new Promise((resolve) => setTimeout(resolve, 150)); });
    expect(machineService.jog).toHaveBeenCalledTimes(calls);
  });

  it('never resumes a released press when an in-flight jog resolves late', async () => {
    connectMachine();
    let finish!: (token: string) => void;
    vi.mocked(machineService.jog).mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
    render(<MovePanel />);
    fireEvent.click(screen.getByRole('radio', { name: 'Continuous jog' }));
    const up = screen.getByRole('button', { name: 'Jog Up' });
    fireEvent.pointerDown(up, { pointerId: 1 });
    await waitFor(() => expect(machineService.jog).toHaveBeenCalledTimes(1));
    fireEvent.pointerUp(up, { pointerId: 1 });
    expect(machineService.jogCancel).toHaveBeenCalledTimes(1);
    await act(async () => {
      finish('late-token');
      await new Promise((resolve) => setTimeout(resolve, 150));
    });
    expect(machineService.jog).toHaveBeenCalledTimes(1);
  });

  it('selects a step size on the dial and jogs that distance on a tap', async () => {
    connectMachine();
    useUiStore.setState({ moveWindowJogDistanceMm: 10, moveWindowJogFeedRateMmMin: 1500 });
    render(<MovePanel />);
    const stepOne = screen.getByRole('radio', { name: '1' });
    expect(stepOne.getAttribute('aria-checked')).toBe('false');
    expect(screen.getByRole('radio', { name: '10' }).getAttribute('aria-checked')).toBe('true');
    fireEvent.click(stepOne);
    expect(useUiStore.getState().moveWindowJogDistanceMm).toBe(1);
    expect(screen.getByRole('radio', { name: '1' }).getAttribute('aria-checked')).toBe('true');

    const up = screen.getByRole('button', { name: 'Jog Up' });
    fireEvent.pointerDown(up, { pointerId: 1 });
    fireEvent.pointerUp(up, { pointerId: 1 });
    await waitFor(() => {
      expect(machineService.jog).toHaveBeenCalledWith(0, 1, 1500, null);
    });
    expect(machineService.jog).toHaveBeenCalledTimes(1);
    // Let the post-jog status recheck finish so it does not leak into later tests.
    await waitFor(() => expect((up as HTMLButtonElement).disabled).toBe(false));
  });

  it('shows a Stop Jog button while jogging that cancels the jog', async () => {
    connectMachine();
    useMachineStore.setState({
      machineStatus: makeMachineStatus({
        run_state: 'jog',
        work_position: { x: 12, y: 34, z: 0 },
      }),
    });

    render(<MovePanel />);
    fireEvent.click(screen.getByTestId('stop-jog-button'));

    await waitFor(() => {
      expect(machineService.jogCancel).toHaveBeenCalled();
    });
  });

  it('hides the Stop Jog button when the machine is idle', async () => {
    connectMachine();

    render(<MovePanel />);
    await waitFor(() => {
      expect(machineService.getSavedPositions).toHaveBeenCalled();
    });
    expect(screen.queryByTestId('stop-jog-button')).toBeNull();
  });

  it('serializes finite jog clicks and rechecks until the machine is idle', async () => {
    connectMachine();
    useMachineStore.setState({
      capabilities: {
        ...useMachineStore.getState().capabilities!,
        can_jog_continuous: false,
      },
    });
    vi.mocked(machineService.getMachineStatus)
      .mockResolvedValueOnce(makeMachineStatus({ run_state: 'jog' }))
      .mockResolvedValue(makeMachineStatus({ run_state: 'idle' }));

    render(<MovePanel />);
    const jogUp = screen.getByRole('button', { name: 'Jog Up' });
    fireEvent.pointerDown(jogUp, { pointerId: 1 });
    fireEvent.pointerUp(jogUp, { pointerId: 1 });
    fireEvent.pointerDown(jogUp, { pointerId: 2 });
    fireEvent.pointerUp(jogUp, { pointerId: 2 });

    await waitFor(
      () => {
        expect(machineService.jog).toHaveBeenCalledTimes(1);
        expect(machineService.getMachineStatus).toHaveBeenCalledTimes(3);
        expect((jogUp as HTMLButtonElement).disabled).toBe(false);
      },
      { timeout: 1_500 },
    );
  });

  it('jogs a configured GRBL Z axis with the shared distance and profile Z feed', async () => {
    connectMachine();
    useUiStore.setState({
      moveWindowJogDistanceMm: 2.5,
      moveWindowJogFeedRateMmMin: 1500,
    });
    useMachineStore.setState({
      profiles: [
        makeMachineProfile({
          supports_z_moves: true,
          z_move_feed_mm_min: 240,
        }),
      ],
      loadProfiles: vi.fn().mockResolvedValue(undefined),
    });

    render(<MovePanel />);
    const positive = screen.getByTestId('auxiliary-axis-jog-positive');
    const negative = screen.getByTestId('auxiliary-axis-jog-negative');

    fireEvent.click(positive);
    await waitFor(() => {
      expect(machineService.jog).toHaveBeenCalledWith(0, 0, 240, 2.5);
      expect((negative as HTMLButtonElement).disabled).toBe(false);
    });

    fireEvent.click(negative);
    await waitFor(() => {
      expect(machineService.jog).toHaveBeenCalledWith(0, 0, 240, -2.5);
    });
  });

  it('keeps manual Z jog hidden unless the active profile enables safe Z movement', async () => {
    connectMachine();
    render(<MovePanel />);
    await waitFor(() => expect(machineService.getSavedPositions).toHaveBeenCalled());
    expect(screen.queryByTestId('auxiliary-axis-jog-positive')).toBeNull();

    cleanup();
    connectMachine();
    useMachineStore.setState({
      profiles: [makeMachineProfile({ supports_z_moves: true, rotary_enabled: true })],
      loadProfiles: vi.fn().mockResolvedValue(undefined),
    });
    render(<MovePanel />);
    await waitFor(() => expect(machineService.getSavedPositions).toHaveBeenCalled());
    expect(screen.queryByTestId('auxiliary-axis-jog-positive')).toBeNull();
  });

  it('jogs the configured Ruida lift-table channel in finite profile-speed steps', async () => {
    connectMachine();
    useUiStore.setState({ moveWindowJogDistanceMm: 2.5 });
    useMachineStore.setState({
      profiles: [
        makeMachineProfile({
          firmware_type: 'ruida',
          ruida_table_axis: 'u',
          z_move_feed_mm_min: 240,
        }),
      ],
      loadProfiles: vi.fn().mockResolvedValue(undefined),
    });

    render(<MovePanel />);
    expect(screen.getByText('Lift table (U axis)')).toBeDefined();

    fireEvent.click(screen.getByTestId('auxiliary-axis-jog-positive'));
    await waitFor(() => {
      expect(machineService.jog).toHaveBeenCalledWith(0, 0, 240, 2.5);
    });

    await waitFor(() => {
      expect((screen.getByTestId('auxiliary-axis-jog-negative') as HTMLButtonElement).disabled).toBe(
        false,
      );
    });

    fireEvent.click(screen.getByTestId('auxiliary-axis-jog-negative'));
    await waitFor(() => {
      expect(machineService.jog).toHaveBeenCalledWith(0, 0, 240, -2.5);
    });
  });

  it('keeps Ruida lift-table controls hidden until a Z or U channel is selected', async () => {
    connectMachine();
    useMachineStore.setState({
      profiles: [makeMachineProfile({ firmware_type: 'ruida', ruida_table_axis: 'disabled' })],
      loadProfiles: vi.fn().mockResolvedValue(undefined),
    });

    render(<MovePanel />);
    await waitFor(() => {
      expect(machineService.getSavedPositions).toHaveBeenCalled();
    });
    expect(screen.queryByTestId('auxiliary-axis-jog-positive')).toBeNull();
  });

  it('keeps Move Laser to Selection as machine motion', async () => {
    connectMachine();
    useProjectStore.setState({
      project: makeProject({
        workspace: { bed_width_mm: 400, bed_height_mm: 400, origin: 'bottom_left' },
      }),
      selectedObjectIds: ['obj-1'],
    });

    render(<MovePanel />);
    fireEvent.click(screen.getByRole('button', { name: 'Laser to Selection' }));

    await waitFor(() => {
      expect(machineService.moveLaserToProjectPoint).toHaveBeenCalled();
    });
  });

  it('interrupts a pending fire start on release and stops a late token', async () => {
    connectMachine();
    useMachineStore.setState({
      profiles: [makeMachineProfile({ enable_laser_fire_button: true, default_fire_power_percent: 1 })],
      activeProfileId: 'profile-1',
    });
    let finish!: () => void;
    vi.mocked(machineService.laserFireStart).mockImplementationOnce(() => new Promise(resolve => {
      finish = () => resolve({
        token: 'late', power_percent: 1, s_value: 10, keepalive_interval_ms: 250, max_duration_ms: 10000,
      });
    }));
    render(<MovePanel />);
    const button = screen.getByRole('button', { name: 'Hold to Fire' });
    fireEvent.pointerDown(button, { pointerId: 1 });
    fireEvent.pointerUp(button, { pointerId: 1 });
    expect(machineService.laserFireStop).toHaveBeenCalledWith(null);
    await act(async () => finish());
    expect(machineService.laserFireStop).toHaveBeenCalledWith('late');
  });

  it('shows Fire only when the active profile opts in and stops on release', async () => {
    connectMachine();
    useMachineStore.setState({
      profiles: [
        makeMachineProfile({ enable_laser_fire_button: true, default_fire_power_percent: 1 }),
      ],
      activeProfileId: 'profile-1',
    });

    render(<MovePanel />);
    const fireButton = screen.getByRole('button', { name: 'Hold to Fire' });
    await act(async () => {
      fireEvent.pointerDown(fireButton, { pointerId: 1 });
    });

    await waitFor(() => {
      expect(machineService.laserFireStart).toHaveBeenCalledWith(1);
    });
    await Promise.resolve();

    await act(async () => {
      window.dispatchEvent(new Event('blur'));
    });

    await waitFor(() => {
      expect(machineService.laserFireStop).toHaveBeenCalledWith('fire-token');
    });
  });

  it('keeps a GRBL connection visible without presenting a missing work offset as zero', async () => {
    connectMachine();
    useMachineStore.setState({
      capabilities: { ...useMachineStore.getState().capabilities!, reports_absolute_position: true },
      machineStatus: makeMachineStatus({ run_state: 'idle', work_position_unavailable: true }),
    });
    render(<MovePanel />);
    await waitFor(() => expect(machineService.getSavedPositions).toHaveBeenCalled());
    expect(screen.getByTestId('move-machine-state').textContent).toBe('Idle');
    expect(screen.getByRole('group', { name: 'Current: --' })).toBeTruthy();
  });

  it('keeps Ruida status visible without treating a missing position as zero', async () => {
    connectMachine();
    useMachineStore.setState({
      runtimeControllerModel: 'ruida',
      capabilities: { ...useMachineStore.getState().capabilities!, reports_absolute_position: true },
      machineStatus: makeMachineStatus({ run_state: 'idle', position_unavailable: true }),
    });
    render(<MovePanel />);
    await waitFor(() => expect(machineService.getSavedPositions).toHaveBeenCalled());
    expect(screen.getByTestId('move-machine-state').textContent).toBe('Idle');
    expect(screen.getByRole('group', { name: 'Current: --' })).toBeTruthy();
    expect((screen.getByRole('button', { name: 'Get Position' }) as HTMLButtonElement).disabled).toBe(false);
  });

  it('shows the laser run state without treating default numbers as measurements', async () => {
    connectMachine();
    useMachineStore.setState({
      runtimeControllerModel: 'bsl',
      capabilities: { ...useMachineStore.getState().capabilities!, reports_absolute_position: false },
      machineStatus: makeMachineStatus({ run_state: 'idle' }),
    });
    render(<MovePanel />);
    await waitFor(() => expect(machineService.getSavedPositions).toHaveBeenCalled());
    expect(screen.getByTestId('move-machine-state').textContent).toBe('Idle');
    expect((screen.getByRole('button', { name: 'Get Position' }) as HTMLButtonElement).disabled).toBe(true);
    expect(screen.queryByTestId('move-status-telemetry')).toBeNull();
  });

  it('offers Lihuiyu only capability-backed controls instead of erroring buttons', async () => {
    connectMachine();
    useMachineStore.setState({
      controllerSelection: { mode: 'known_driver', driver: 'lihuiyu' },
      capabilities: {
        can_home: true,
        can_jog: true,
        can_jog_continuous: false,
        can_unlock: true,
        can_pause_resume: true,
        can_set_origin: false,
        can_frame: true,
        can_run_job: true,
        reports_absolute_position: false,
        can_manual_fire: false,
        can_adjust_overrides: false,
        supports_rotary: false,
        supports_cylinder: false,
        supports_camera_alignment: false,
      },
      profiles: [
        makeMachineProfile({ enable_laser_fire_button: true, default_fire_power_percent: 1 }),
      ],
      activeProfileId: 'profile-1',
    });

    render(<MovePanel />);
    await waitFor(() => expect(machineService.getSavedPositions).toHaveBeenCalled());

    // The backend rejects manual fire and continuous jog on Lihuiyu; the
    // controls must not render as always-erroring buttons.
    expect(screen.queryByRole('button', { name: 'Hold to Fire' })).toBeNull();
    expect(screen.queryByRole('radio', { name: 'Continuous jog' })).toBeNull();
    expect(screen.queryByText('Select ∞ and hold an arrow to jog continuously.')).toBeNull();
    expect((screen.getByTestId('goto-machine-zero-button') as HTMLButtonElement).disabled).toBe(
      true,
    );
  });

  it('disables Home and jog when the controller lacks those capabilities', async () => {
    connectMachine();
    useMachineStore.setState({
      // Mirrors experimental_acknowledged_gcode (Marlin/Smoothieware).
      capabilities: {
        can_home: false,
        can_jog: false,
        can_jog_continuous: false,
        can_unlock: false,
        can_pause_resume: false,
        can_set_origin: false,
        can_frame: true,
        can_run_job: true,
        reports_absolute_position: false,
        can_manual_fire: false,
        can_adjust_overrides: false,
        supports_rotary: false,
        supports_cylinder: false,
        supports_camera_alignment: false,
      },
      profiles: [makeMachineProfile({ supports_z_moves: true })],
      activeProfileId: 'profile-1',
    });

    render(<MovePanel />);
    await waitFor(() => expect(machineService.getSavedPositions).toHaveBeenCalled());

    // The backend rejects home/jog for these controllers; the buttons must
    // not present as live controls that always error.
    expect((screen.getByRole('button', { name: 'Home' }) as HTMLButtonElement).disabled).toBe(true);
    const jogUp = screen.getByRole('button', { name: 'Jog Up' });
    expect((jogUp as HTMLButtonElement).disabled).toBe(true);
    expect(
      (screen.getByTestId('auxiliary-axis-jog-positive') as HTMLButtonElement).disabled,
    ).toBe(true);
  });

  it('offers Ruida only the manual controls implemented by its native adapter', async () => {
    connectMachine();
    useMachineStore.setState({
      controllerSelection: { mode: 'known_driver', driver: 'ruida' },
      // Mirrors the Ruida adapter's DeviceCapabilities.
      capabilities: {
        can_home: true,
        can_jog: true,
        can_jog_continuous: false,
        can_unlock: false,
        can_pause_resume: true,
        can_set_origin: false,
        can_frame: true,
        can_run_job: true,
        reports_absolute_position: false,
        can_manual_fire: false,
        can_adjust_overrides: false,
        supports_rotary: false,
        supports_cylinder: false,
        supports_camera_alignment: false,
      },
      profiles: [makeMachineProfile({ enable_laser_fire_button: true })],
      activeProfileId: 'profile-1',
    });
    useProjectStore.setState({
      project: makeProject({ user_origin: [10, 20] }),
      selectedObjectIds: ['obj-1'],
    });

    render(<MovePanel />);

    await waitFor(() => {
      expect(machineService.getSavedPositions).toHaveBeenCalled();
    });

    expect((screen.getByRole('button', { name: 'Home' }) as HTMLButtonElement).disabled).toBe(
      false,
    );
    expect((screen.getByTestId('goto-button') as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByTestId('goto-machine-zero-button') as HTMLButtonElement).disabled).toBe(
      true,
    );
    expect((screen.getByRole('button', { name: 'Set Origin' }) as HTMLButtonElement).disabled).toBe(
      true,
    );
    expect((screen.getByRole('button', { name: 'Go Origin' }) as HTMLButtonElement).disabled).toBe(
      true,
    );
    expect(
      (screen.getByRole('button', { name: 'Laser to Selection' }) as HTMLButtonElement).disabled,
    ).toBe(true);
    expect(screen.queryByRole('button', { name: 'Hold to Fire' })).toBeNull();
  });
});


describe('unreferenced position guidance', () => {
  it('explains a startup zero and removes the hint after homing completes', async () => {
    connectMachine();
    render(<MovePanel />);
    await waitFor(() => expect(machineService.getSavedPositions).toHaveBeenCalled());
    expect(screen.getByText(/Position not homed/)).toBeTruthy();
    act(() => useMachineStore.setState({ machineCoordinatesValid: true }));
    expect(screen.queryByText(/Position not homed/)).toBeNull();
  });
});

describe('cancelling a jog press', () => {
  it.each(['blur', 'pointercancel', 'unmount'])('%s before release never starts a jog', async (end) => {
    connectMachine();
    const { unmount } = render(<MovePanel />);
    const up = await screen.findByRole('button', { name: 'Jog Up' });
    vi.mocked(machineService.jog).mockClear();
    fireEvent.pointerDown(up, { pointerId: 1 });
    expect(machineService.jog).not.toHaveBeenCalled();
    if (end === 'unmount') unmount();
    else fireEvent(window, new Event(end));
    await act(async () => {});
    expect(machineService.jog).not.toHaveBeenCalled();
  });
});

describe('Move panel: go to, saved positions and fire', () => {
  const SAVED_OPEN_KEY = 'beambench.movePanel.savedPositionsOpen';
  const TWO_POSITIONS = [
    { id: 'a', name: 'Spot A', x: 10, y: 20, z: null },
    { id: 'b', name: 'Spot B', x: 30, y: 40, z: null },
  ];

  beforeEach(() => localStorage.clear());
  afterEach(() => {
    localStorage.clear();
    vi.mocked(machineService.getSavedPositions).mockResolvedValue([]);
  });

  async function renderConnected() {
    render(<MovePanel />);
    await waitFor(() => expect(machineService.getSavedPositions).toHaveBeenCalled());
  }

  function savedToggle() {
    return screen.getByRole('button', { name: /^Saved positions \(\d+\)$/ });
  }

  it('Go is the tinted machine-move button, never solid accent', async () => {
    connectMachine();
    await renderConnected();
    const go = screen.getByTestId('goto-button');
    expect(go.className).not.toMatch(/(^|\s)bg-bb-accent(\s|$)/);
    expect(go.className).toContain('text-bb-accent');
    expect(go.textContent).toBe('Go');
  });

  it('shows the Return to Homed XY help as a tooltip on focus', async () => {
    connectMachine();
    useMachineStore.setState({ machineCoordinatesValid: true });
    await renderConnected();
    const back = screen.getByRole('button', { name: 'Return to Homed XY' });
    expect(back.getAttribute('title')).toBeNull();
    fireEvent.focus(back);
    expect(screen.getByRole('tooltip').textContent).toBe(
      'Returns X/Y to the position reported after homing. Leaves Z unchanged.',
    );
  });

  it('keeps the Return to Homed XY help as a native title while it is disabled', async () => {
    connectMachine();
    await renderConnected();
    const back = screen.getByRole('button', { name: 'Return to Homed XY' }) as HTMLButtonElement;
    expect(back.disabled).toBe(true);
    expect(back.title).toBe('Returns X/Y to the position reported after homing. Leaves Z unchanged.');
  });

  it('collapses Saved positions when none are saved', async () => {
    connectMachine();
    await renderConnected();
    const toggle = savedToggle();
    expect(toggle.textContent).toContain('Saved positions');
    expect(toggle.textContent).toContain('(0)');
    expect(toggle.getAttribute('aria-expanded')).toBe('false');
    expect(screen.queryByText('No saved positions')).toBeNull();
    // Offer Save immediately. There is nothing to manage yet.
    expect(screen.getByRole('button', { name: '+ Save Current' })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Manage' })).toBeNull();
    fireEvent.click(toggle);
    expect(toggle.getAttribute('aria-expanded')).toBe('true');
    expect(screen.getByText('No saved positions')).toBeInTheDocument();
    expect(localStorage.getItem(SAVED_OPEN_KEY)).toBe('1');
  });

  it('expands Saved positions with two saved, and remembers a collapse', async () => {
    connectMachine();
    vi.mocked(machineService.getSavedPositions).mockResolvedValue(TWO_POSITIONS);
    await renderConnected();
    expect(await screen.findByText('Spot A (10, 20)')).toBeInTheDocument();
    const toggle = savedToggle();
    expect(toggle.textContent).toContain('(2)');
    expect(toggle.getAttribute('aria-expanded')).toBe('true');
    fireEvent.click(toggle);
    expect(toggle.getAttribute('aria-expanded')).toBe('false');
    expect(screen.queryByText('Spot A (10, 20)')).toBeNull();
    expect(localStorage.getItem(SAVED_OPEN_KEY)).toBe('0');

    cleanup();
    vi.mocked(machineService.getSavedPositions).mockClear();
    await renderConnected();
    await waitFor(() => expect(savedToggle().textContent).toContain('(2)'));
    expect(savedToggle().getAttribute('aria-expanded')).toBe('false');
  });

  it('gives each saved row Go its own accessible name', async () => {
    connectMachine();
    useUiStore.setState({ moveWindowJogFeedRateMmMin: 1500 });
    vi.mocked(machineService.getSavedPositions).mockResolvedValue(TWO_POSITIONS);
    await renderConnected();
    const goA = await screen.findByRole('button', { name: 'Go Spot A' });
    const goB = screen.getByRole('button', { name: 'Go Spot B' });
    expect(goA.textContent).toBe('Go');
    expect(goB.textContent).toBe('Go');
    expect(goA.className).not.toMatch(/(^|\s)bg-bb-accent(\s|$)/);
    expect(screen.getAllByRole('button', { name: 'Go' })).toHaveLength(1);
    fireEvent.click(goB);
    await waitFor(() => expect(machineService.moveLaserTo).toHaveBeenCalledWith(30, 40, 1500, null));
  });

  it('opens the Save Position form inside the expanded section and saves', async () => {
    connectMachine();
    vi.mocked(machineService.savePosition).mockResolvedValueOnce([TWO_POSITIONS[0]!]);
    await renderConnected();
    expect(savedToggle().getAttribute('aria-expanded')).toBe('false');
    fireEvent.click(screen.getByRole('button', { name: '+ Save Current' }));
    expect(savedToggle().getAttribute('aria-expanded')).toBe('true');
    const name = screen.getByRole('textbox', { name: 'Position name' });
    expect(name.closest('[data-bottom-section="saved"]')).not.toBeNull();
    fireEvent.change(name, { target: { value: 'Spot A' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(machineService.savePosition).toHaveBeenCalledWith('Spot A', 12, 34, null));
    expect(await screen.findByText('Spot A (10, 20)')).toBeInTheDocument();
  });

  it('manages positions inline with labelled delete buttons', async () => {
    connectMachine();
    vi.mocked(machineService.getSavedPositions).mockResolvedValue(TWO_POSITIONS);
    await renderConnected();
    await screen.findByText('Spot A (10, 20)');
    fireEvent.click(screen.getByRole('button', { name: 'Manage' }));
    expect(screen.getByText('Manage Positions').closest('[data-bottom-section="saved"]')).not.toBeNull();
    const deletes = screen.getAllByRole('button', { name: 'Delete position' });
    expect(deletes).toHaveLength(2);
    fireEvent.click(deletes[1]!);
    await waitFor(() => expect(machineService.deleteSavedPosition).toHaveBeenCalledWith('b'));
    fireEvent.click(screen.getAllByRole('button', { name: 'Close' })[0]!);
    expect(screen.queryByText('Manage Positions')).toBeNull();
  });

  it('offers inch step sizes and sets the matching distance', async () => {
    connectMachine();
    useAppStore.setState({ settings: { display_unit: 'inches', speed_time_unit: 'minutes' } as never });
    await renderConnected();
    const steps = screen.getByRole('radiogroup', { name: 'Step Size (in)' });
    const radios = Array.from(steps.querySelectorAll('[role="radio"]')).map((r) => r.textContent);
    expect(radios).toEqual(['0.005', '0.05', '0.5', '2', '∞']);
    fireEvent.click(screen.getByRole('radio', { name: '0.5' }));
    expect(useUiStore.getState().moveWindowJogDistanceMm).toBeCloseTo(12.7);
    fireEvent.click(screen.getByRole('radio', { name: '0.005' }));
    expect(useUiStore.getState().moveWindowJogDistanceMm).toBeCloseTo(0.127);
    expect(screen.getByRole('radio', { name: '0.005' }).getAttribute('aria-checked')).toBe('true');
  });

  it('Hold to Fire is amber, fills solid while held and stops on release', async () => {
    connectMachine();
    useMachineStore.setState({
      profiles: [makeMachineProfile({ enable_laser_fire_button: true, default_fire_power_percent: 2 })],
    });
    await renderConnected();
    const fire = screen.getByRole('button', { name: 'Hold to Fire' });
    expect(fire.className).not.toMatch(/red|bb-error/);
    expect(fire.className).toContain('text-bb-warning');
    expect(fire.className).not.toContain('animate-pulse');
    expect(fire.closest('[data-bottom-section="safety"]')!.className).not.toMatch(/red|bg-bb-error/);
    expect(screen.getByText('Power: 2%').className).toContain('text-hint');
    await act(async () => {
      fireEvent.pointerDown(fire, { pointerId: 1 });
    });
    await waitFor(() => expect(machineService.laserFireStart).toHaveBeenCalledWith(2));
    expect(fire.className).toContain('!bg-bb-warning');
    expect(fire.className).toContain('!text-bb-on-warning');
    expect(fire.className).toContain('animate-pulse');
    expect(fire.className).toContain('motion-reduce:animate-none');
    await act(async () => {
      fireEvent.pointerUp(fire, { pointerId: 1 });
    });
    await waitFor(() => expect(machineService.laserFireStop).toHaveBeenCalledWith('fire-token'));
    expect(fire.className).not.toContain('animate-pulse');
  });
});
