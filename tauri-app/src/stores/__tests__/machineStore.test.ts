import { describe, it, expect, vi, beforeEach } from 'vitest';
import i18n from '../../i18n';
import { useRemoteHostStore } from '../remoteHostStore';
import {
  consumeSuppressedProfileEvent,
  notifyDepthPassStopped,
  resetSuppressedProfileEvents,
  suppressProfileEvent,
  useMachineStore,
} from '../machineStore';
import { useCameraStore } from '../cameraStore';
import { useNotificationStore } from '../notificationStore';
import { useProjectStore } from '../projectStore';

vi.mock('../../services/machineService', () => ({
  machineService: {
    listSerialPorts: vi.fn(),
    connect: vi.fn(),
    beginControllerConnection: vi.fn(),
    connectSerialManually: vi.fn(),
    beginNetworkControllerConnection: vi.fn(),
    listLihuiyuUsbDevices: vi.fn(),
    beginUsbControllerConnection: vi.fn(),
    continueControllerConnection: vi.fn(),
    disconnect: vi.fn(),
    getMachineStatus: vi.fn(),
    getMachineCoordinatesValid: vi.fn(),
    getSessionState: vi.fn(),
    home: vi.fn(),
    unlock: vi.fn(),
    jog: vi.fn(),
    runPreflightCheck: vi.fn(),
    startJob: vi.fn(),
    getJobProgress: vi.fn(),
    pauseJob: vi.fn(),
    resumeJob: vi.fn(),
    cancelJob: vi.fn(),
    getMachineProfiles: vi.fn(),
    saveMachineProfile: vi.fn(),
    deleteMachineProfile: vi.fn(),
    setActiveProfile: vi.fn(),
    emergencyStop: vi.fn(),
    setWorkOrigin: vi.fn(),
    resetWorkOrigin: vi.fn(),
    frameJob: vi.fn(),
  },
}));

vi.mock('../../services/discoveryService', () => ({
  discoveryService: {
    getDiscoveryState: vi.fn(),
    startDiscovery: vi.fn(),
    cancelDiscovery: vi.fn(),
    connectCandidate: vi.fn(),
    bootstrapProfile: vi.fn(),
  },
}));

vi.mock('../../services/appService', () => ({
  appService: {
    getSettings: vi.fn(),
  },
}));

vi.mock('../../services/previewService', () => ({
  previewService: {
    updateOptimizationSettings: vi.fn(),
    getOptimizationSettings: vi.fn(),
    generatePreview: vi.fn(),
    cancelPlanning: vi.fn(),
    exportGcode: vi.fn(),
  },
}));

import { appService } from '../../services/appService';
import { cameraService } from '../../services/cameraService';
import { discoveryService } from '../../services/discoveryService';
import { machineService } from '../../services/machineService';
import { usePreviewStore } from '../previewStore';
import type { AppSettings } from '../../types/commands';
import type { JobProgress, MachineProfile } from '../../types/machine';
import { makeJobProgress, makeMachineStatus, makeProject } from '../../test-utils/projectFixtures';

const mockedApp = appService as unknown as {
  getSettings: ReturnType<typeof vi.fn>;
};
const mockedMachine = machineService as unknown as {
  beginControllerConnection: ReturnType<typeof vi.fn>;
  connectSerialManually: ReturnType<typeof vi.fn>;
  beginNetworkControllerConnection: ReturnType<typeof vi.fn>;
  listLihuiyuUsbDevices: ReturnType<typeof vi.fn>;
  beginUsbControllerConnection: ReturnType<typeof vi.fn>;
  continueControllerConnection: ReturnType<typeof vi.fn>;
  disconnect: ReturnType<typeof vi.fn>;
  cancelJob: ReturnType<typeof vi.fn>;
  frameJob: ReturnType<typeof vi.fn>;
  getMachineStatus: ReturnType<typeof vi.fn>;
  getMachineCoordinatesValid: ReturnType<typeof vi.fn>;
  getSessionState: ReturnType<typeof vi.fn>;
  startJob: ReturnType<typeof vi.fn>;
  runPreflightCheck: ReturnType<typeof vi.fn>;
  getMachineProfiles: ReturnType<typeof vi.fn>;
  saveMachineProfile: ReturnType<typeof vi.fn>;
  deleteMachineProfile: ReturnType<typeof vi.fn>;
  setActiveProfile: ReturnType<typeof vi.fn>;
  emergencyStop: ReturnType<typeof vi.fn>;
};
const mockedDiscovery = discoveryService as unknown as {
  connectCandidate: ReturnType<typeof vi.fn>;
  bootstrapProfile: ReturnType<typeof vi.fn>;
};
const initialCameraState = useCameraStore.getState();

function makeProfile(overrides: Partial<MachineProfile> = {}): MachineProfile {
  return {
    id: 'profile-1',
    name: 'Test Laser',
    bed_width_mm: 400,
    bed_height_mm: 300,
    max_speed_mm_min: 3000,
    max_power_percent: 100,
    s_value_max: 1000,
    homing_enabled: true,
    default_baud_rate: 115200,
    firmware_type: 'GRBL',
    notes: '',
    origin: 'top_left',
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
    use_g0_for_overscan: false,
    scanning_offsets: [],
    enable_scanning_offset: false,
    dot_width_mm: 0,
    enable_dot_width: false,
    ...overrides,
  };
}

function makeSettings(overrides: Partial<AppSettings> = {}): AppSettings {
  return {
    display_unit: 'mm',
    autosave_enabled: true,
    autosave_interval_secs: 300,
    machine_profiles: [],
    active_profile_id: null,
    recent_files: [],
    api_enabled: false,
    api_port: 8080,
    api_localhost_only: false,
    ui_theme: 'dark',
    dark_mode: false,
    antialiasing: false,
    filled_rendering: false,
    reduce_motion: false,
    show_palette_labels: false,
    cursor_size: 'normal',
    toolbar_icon_size: 'normal',
    click_tolerance_px: 5,
    snap_threshold_px: 5,
    grid_spacing_mm: 10,
    nudge_step_mm: 5,
    nudge_step_fine_mm: 1,
    nudge_step_coarse_mm: 20,
    scroll_zoom: true,
    debug_log_enabled: false,
    panel_layout: null,
    saved_positions: [],
    last_radius_mm: 5,
    image_presets: [],
    custom_hotkeys: {},
    export_settings: { last_directory: null, last_format: 'svg', filename_stem: null },
    ...overrides,
  };
}

describe('machineStore frame-selected toggle', () => {
  // The former "optimization settings" suite in this block was removed
  // with the machine-scoped optimization state and actions.
  // Coverage now lives in `projectStore.test.ts::setOptimization*`
  // (store action) and `commands::project::tests::set_optimization_*`
  // (Rust IPC). Only the still-relevant frame-selected-only test stays.
  beforeEach(() => {
    vi.clearAllMocks();
    mockedMachine.getMachineCoordinatesValid.mockResolvedValue(false);
    resetSuppressedProfileEvents();
    usePreviewStore.setState({
      invalidate: vi.fn(),
    });
    useMachineStore.setState({
      frameSelectedOnly: false,
      loading: false,
      error: null,
      controllerSelection: { mode: 'known_driver', driver: 'grbl' },
      controllerConnectionChallenge: null,
    });
    useProjectStore.setState({
      ...useProjectStore.getState(),
      advanceAutoVariableText: vi.fn().mockResolvedValue(true),
    });
    useCameraStore.setState(initialCameraState, true);
    useNotificationStore.setState({ notifications: [] });
  });

  it('frameSelectedOnly renamed from cutSelectedOnly works correctly', () => {
    useMachineStore.getState().setFrameSelectedOnly(true);
    expect(useMachineStore.getState().frameSelectedOnly).toBe(true);

    useMachineStore.getState().setFrameSelectedOnly(false);
    expect(useMachineStore.getState().frameSelectedOnly).toBe(false);
  });

  it('acknowledges a remote stop without attributing the laptop connection state to the host', async () => {
    mockedMachine.emergencyStop.mockResolvedValue(undefined);
    mockedMachine.getSessionState.mockResolvedValue('disconnected');
    useRemoteHostStore.setState({ enabled: true });
    try {
      await useMachineStore.getState().emergencyStop();
      expect(mockedMachine.getSessionState).not.toHaveBeenCalled();
      const notifications = useNotificationStore.getState().notifications;
      expect(notifications[notifications.length - 1]).toMatchObject({
        type: 'success', message: i18n.t('notifications.machine.estop_sent'),
      });
    } finally {
      useRemoteHostStore.setState({ enabled: false });
    }
  });

  it('ends framing with its own notice and ignores a click event passed as the notice', async () => {
    mockedMachine.emergencyStop.mockResolvedValue(undefined);
    mockedMachine.getSessionState.mockResolvedValue('ready');
    const last = () => useNotificationStore.getState().notifications.slice(-1)[0];
    await useMachineStore.getState().emergencyStop('Framing stopped');
    expect(last()).toMatchObject({ type: 'success', message: 'Framing stopped' });
    await useMachineStore.getState().emergencyStop({ type: 'click' } as never);
    expect(last()).toMatchObject({ type: 'success', message: i18n.t('notifications.machine.estop_sent') });
    expect(mockedMachine.emergencyStop).toHaveBeenCalledTimes(2);
  });

  it('says which pass a sliced job reached when Stop ends it', async () => {
    mockedMachine.emergencyStop.mockResolvedValue(undefined);
    mockedMachine.getSessionState.mockResolvedValue('ready');
    useMachineStore.setState({
      jobProgress: makeJobProgress({ state: 'running', depth_pass: { pass: 2, total: 5 } }),
    });

    await useMachineStore.getState().emergencyStop();

    expect(useMachineStore.getState().jobProgress).toBeNull();
    const messages = useNotificationStore.getState().notifications.map((n) => n.message);
    expect(messages).toContain(
      i18n.t('panels.machine.job_progress.depth_stopped', { pass: 2, total: 5 }),
    );
  });

  it('says which pass a sliced job reached when Stop ends it on a remote host', async () => {
    mockedMachine.emergencyStop.mockResolvedValue(undefined);
    const progress = makeJobProgress({ state: 'running', depth_pass: { pass: 3, total: 5 } });
    useRemoteHostStore.setState({
      enabled: true,
      snapshot: { progress } as NonNullable<ReturnType<typeof useRemoteHostStore.getState>['snapshot']>,
    });
    try {
      await useMachineStore.getState().emergencyStop();
    } finally {
      useRemoteHostStore.setState({ enabled: false, snapshot: null });
    }
    const messages = useNotificationStore.getState().notifications.map((n) => n.message);
    expect(messages).toContain(
      i18n.t('panels.machine.job_progress.depth_stopped', { pass: 3, total: 5 }),
    );
  });

  it('names the round when a repeated sliced layer stops', () => {
    notifyDepthPassStopped({ pass: 3, total: 5, round: { round: 2, of: 4 } });
    const messages = useNotificationStore.getState().notifications.map((n) => n.message);
    expect(messages).toContain(
      'Last reported round 2 of 4, pass 3 of 5. Check the work before choosing Start at pass.',
    );
  });

  it.each(['stop', 'status'] as const)(
    'keeps a newer production job when the previous Emergency Stop has a late %s reply',
    async (delay) => {
      let release!: () => void;
      const pending = new Promise<void>((resolve) => { release = resolve; });
      mockedMachine.emergencyStop.mockResolvedValue(undefined);
      mockedMachine.getSessionState.mockResolvedValue('running');
      if (delay === 'stop') mockedMachine.emergencyStop.mockReturnValueOnce(pending);
      else mockedMachine.getSessionState.mockReturnValueOnce(pending.then(() => 'running'));

      useMachineStore.setState({ sessionState: 'ready', jobProgress: null });
      const stop = useMachineStore.getState().emergencyStop();
      await Promise.resolve();
      if (delay === 'status') expect(mockedMachine.getSessionState).toHaveBeenCalled();

      const running = makeJobProgress({ state: 'running', part: { number: 2, wanted: 5 } });
      mockedMachine.startJob.mockResolvedValueOnce(running);
      await useMachineStore.getState().startJob();
      release();
      await stop;
      expect(useMachineStore.getState()).toMatchObject({
        activeJobPurpose: 'job',
        jobProgress: running,
      });
    },
  );

  it('emergency stop reflects an automatic reopen recovery as disconnected', async () => {
    mockedMachine.emergencyStop.mockResolvedValue(undefined);
    mockedMachine.getSessionState.mockResolvedValue('disconnected');
    useMachineStore.setState({
      sessionState: 'running',
      connectedPort: 'COM3',
      machineStatus: makeMachineStatus({ run_state: 'run' }),
      jobProgress: makeJobProgress(),
      activeJobPurpose: 'job',
      machineCoordinatesValid: true,
    });

    await useMachineStore.getState().emergencyStop();

    expect(useMachineStore.getState()).toMatchObject({
      sessionState: 'disconnected',
      connectedPort: null,
      machineStatus: null,
      jobProgress: null,
      activeJobPurpose: null,
      machineCoordinatesValid: false,
    });
    const notifications = useNotificationStore.getState().notifications;
    const notification = notifications[notifications.length - 1];
    expect(notification).toMatchObject({ type: 'warning' });
    expect(notification?.message).toBe(i18n.t('notifications.machine.estop_resent_disconnected'));
  });

  it('keeps an unconfirmed emergency stop warning visible and clears stale state', async () => {
    mockedMachine.emergencyStop.mockRejectedValue(
      '[emergency_stop_unconfirmed] Stop delivery failed. Use the physical emergency stop.',
    );
    useMachineStore.setState({
      sessionState: 'running',
      connectedPort: 'COM3',
      machineStatus: makeMachineStatus({ run_state: 'run' }),
      jobProgress: makeJobProgress(),
      machineCoordinatesValid: true,
    });

    await useMachineStore.getState().emergencyStop();

    expect(useMachineStore.getState()).toMatchObject({
      sessionState: 'disconnected',
      connectedPort: null,
      machineStatus: null,
      jobProgress: null,
      machineCoordinatesValid: false,
    });
    const notifications = useNotificationStore.getState().notifications;
    const notification = notifications[notifications.length - 1];
    expect(notification).toMatchObject({ type: 'error' });
    expect(notification?.message).toContain('physical emergency stop');
  });

  it.each(['recovers', 'fails'])(
    'shows the physical stop advice while Emergency Stop keeps trying, then %s',
    async (outcome) => {
      const early = '[emergency_stop_unconfirmed] First try. Use the physical emergency stop.';
      const final = '[emergency_stop_unconfirmed] Last try. Use the physical emergency stop.';
      const warnings = () => useNotificationStore.getState().notifications
        .filter((notification) => notification.message.includes('physical emergency stop'));
      useNotificationStore.setState({ notifications: [] });
      mockedMachine.getSessionState.mockResolvedValue('disconnected');
      let finish!: () => void;
      mockedMachine.emergencyStop.mockReturnValue(new Promise<void>((resolve, reject) => {
        finish = () => (outcome === 'fails' ? reject(final) : resolve());
      }));

      const stop = useMachineStore.getState().emergencyStop();
      useMachineStore.getState().warnStopUnconfirmed(early);

      expect(warnings()).toHaveLength(1);
      expect(warnings()[0]).toMatchObject({ type: 'error' });
      expect(warnings()[0]!.message).toContain('First try');

      finish();
      await stop;

      // One answer on screen: never the old warning next to the result.
      if (outcome === 'fails') {
        expect(warnings()).toHaveLength(1);
        expect(warnings()[0]!.message).toContain('Last try');
      } else {
        expect(warnings()).toHaveLength(0);
      }
    },
  );

  it('runPreflight clears stale reports when the latest preflight fails', async () => {
    mockedMachine.runPreflightCheck.mockRejectedValue(new Error('preflight failed'));
    useMachineStore.setState({
      preflightReport: { outcome: 'pass', checks: [] },
      loading: false,
      error: null,
    });

    await expect(useMachineStore.getState().runPreflight()).resolves.toBeNull();

    const state = useMachineStore.getState();
    expect(state.preflightReport).toBeNull();
    expect(state.error).toBe('Error: preflight failed');
  });

  it('frameJob stores returned progress so polling can stream the frame', async () => {
    const progress = makeJobProgress({ state: 'running', sent_lines: 4, acknowledged_lines: 1 });
    mockedMachine.frameJob.mockResolvedValue(progress);
    useMachineStore.setState({ jobProgress: null, loading: false, error: null });

    const result = await useMachineStore.getState().frameJob('rectangular', ['obj-1'], true);

    expect(mockedMachine.frameJob).toHaveBeenCalledWith('rectangular', ['obj-1'], true, 1000);
    expect(result).toBe(progress);
    expect(useMachineStore.getState()).toMatchObject({
      jobProgress: progress,
      loading: false,
      error: null,
    });
  });

  it('an older poll cannot clear a frame that is still finishing', async () => {
    let reply!: (value: JobProgress | null) => void;
    vi.mocked(machineService.getJobProgress).mockReturnValueOnce(new Promise((resolve) => {
      reply = resolve;
    }));
    useMachineStore.setState({ jobProgress: null });
    const poll = useMachineStore.getState().refreshJobProgress();
    const finishing = makeJobProgress({
      state: 'running',
      continuous_frame: { id: 'frame-1', finishing: true },
    });
    useMachineStore.setState({ jobProgress: finishing });
    reply(null);
    await poll;
    expect(useMachineStore.getState().jobProgress).toBe(finishing);
  });

  it('turns structured frame bounds failures into actionable report context', async () => {
    const project = makeProject({ start_from: 'current_position' });
    useProjectStore.setState({ project, selectedObjectIds: [] });
    mockedMachine.frameJob.mockRejectedValue({
      code: 'planning_failed',
      message: 'Artwork exceeds the workspace bounds',
      details: {
        kind: 'bounds_exceeded',
        workspace_origin: 'top_left',
        violation: {
          axis: 'x',
          boundary: 'min',
          amount_mm: 151.81,
          source_object_id: 'obj-1',
        },
      },
    });

    const result = await useMachineStore.getState().frameJob('rectangular', ['obj-1'], true);

    expect(result).toBeNull();
    expect(useProjectStore.getState().selectedObjectIds).toEqual([]);
    const notifications = useNotificationStore.getState().notifications;
    const notification = notifications[notifications.length - 1];
    expect(notification).toMatchObject({
      type: 'error',
      actionLabel: 'Absolute Coords',
      feedbackContext: {
        action: 'frame',
        frame_mode: 'rectangular',
        frame_laser_on: true,
        selected_object_count: 1,
        error_code: 'planning_failed',
      },
    });
    expect(notification?.message).toContain('Current Position');
    expect(notification?.message).toContain(
      'Move the laser at least 151.81 mm away from the left edge',
    );
    expect(notification?.feedbackContext?.error_details).toMatchObject({
      kind: 'bounds_exceeded',
    });
  });

  it('connect hydrates the first machine status snapshot for connected controls', async () => {
    const status = makeMachineStatus({ run_state: 'idle', work_position: { x: 12, y: 34, z: 0 } });
    mockedMachine.beginControllerConnection.mockResolvedValue({
      status: 'connected',
      session_state: 'ready',
      endpoint: {
        type: 'serial',
        port_name: '/dev/cu.usbserial-210',
        baud_rate: 115200,
      },
      choice: {
        selection: { mode: 'known_driver', driver: 'grbl' },
        driver: 'grbl',
        source: 'known_driver_selection',
        detected_identity: null,
        requires_experimental_mode: false,
        mismatch: false,
        override_scope: null,
        requires_experimental_compatibility_handshake: false,
      },
    });
    mockedMachine.getMachineStatus.mockResolvedValue(status);
    useMachineStore.setState({
      machineStatus: null,
      jobProgress: makeJobProgress({ state: 'completed' }),
      loading: false,
      error: null,
    });

    await useMachineStore.getState().connect('/dev/cu.usbserial-210', 115200);

    expect(mockedMachine.beginControllerConnection).toHaveBeenCalledWith(
      '/dev/cu.usbserial-210',
      115200,
      { mode: 'known_driver', driver: 'grbl' },
    );
    expect(mockedMachine.getMachineStatus).toHaveBeenCalled();
    expect(useMachineStore.getState()).toMatchObject({
      sessionState: 'ready',
      connectedPort: '/dev/cu.usbserial-210',
      machineStatus: status,
      machineCoordinatesValid: false,
      jobProgress: null,
      loading: false,
    });
  });

  it('a manual connection uses the chosen port, speed and confirmed power scale and is not remembered', async () => {
    const status = makeMachineStatus({ run_state: 'idle' });
    mockedMachine.connectSerialManually.mockResolvedValue({
      status: 'connected',
      session_state: 'ready',
      endpoint: { type: 'serial', port_name: 'COM7', baud_rate: 57600 },
      choice: {
        selection: { mode: 'known_driver', driver: 'grbl' },
        driver: 'grbl',
        source: 'known_driver_selection',
        detected_identity: null,
        requires_experimental_mode: false,
        mismatch: false,
        override_scope: null,
        requires_experimental_compatibility_handshake: false,
      },
    });
    mockedMachine.getMachineStatus.mockResolvedValue(status);
    const profile = makeProfile({ s_value_max: 255 });
    useMachineStore.setState({
      profiles: [profile],
      activeProfileId: profile.id,
      loading: false,
      error: null,
    });

    await useMachineStore.getState().connectManually('COM7', 57600, 255);

    expect(mockedMachine.connectSerialManually).toHaveBeenCalledWith('COM7', 57600, 'grbl', 255);
    expect(mockedMachine.beginControllerConnection).not.toHaveBeenCalled();
    // The normal connection's remembered settings stay as they were.
    expect(mockedMachine.saveMachineProfile).not.toHaveBeenCalled();
    expect(useMachineStore.getState()).toMatchObject({
      sessionState: 'ready',
      connectedPort: 'COM7',
      machineStatus: status,
      loading: false,
      error: null,
    });
  });

  it('a refused manual connection is reported and leaves the machine disconnected', async () => {
    mockedMachine.connectSerialManually.mockRejectedValue(
      '[manual_connect_no_status] COM7 opened at 57600 baud, but the controller did not send a GRBL status report.',
    );
    useMachineStore.setState({ sessionState: 'disconnected', loading: false, error: null });

    await useMachineStore.getState().connectManually('COM7', 57600, 1000);

    expect(useMachineStore.getState().sessionState).toBe('disconnected');
    expect(useMachineStore.getState().loading).toBe(false);
    const notifications = useNotificationStore.getState().notifications;
    expect(notifications[notifications.length - 1]?.message).toBe(
      i18n.t('errors.manual_connect_no_status', { port: 'COM7', baud: '57600' }),
    );
  });

  it('connectNetwork preserves a TCP endpoint without inventing serial fields', async () => {
    const status = makeMachineStatus({ run_state: 'idle' });
    const profile = makeProfile();
    mockedMachine.beginNetworkControllerConnection.mockResolvedValue({
      status: 'connected',
      session_state: 'ready',
      endpoint: { type: 'tcp', host: 'fluidnc.local', port: 23 },
      choice: {
        selection: { mode: 'known_driver', driver: 'fluid_nc' },
        driver: 'fluid_nc',
        source: 'known_driver_selection',
        detected_identity: null,
        requires_experimental_mode: true,
        mismatch: false,
        override_scope: null,
        requires_experimental_compatibility_handshake: true,
      },
    });
    mockedMachine.getMachineStatus.mockResolvedValue(status);
    mockedMachine.saveMachineProfile.mockImplementation(async (saved) => saved);
    useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id });

    await useMachineStore
      .getState()
      .connectNetwork('fluidnc.local', 23, { mode: 'known_driver', driver: 'fluid_nc' });

    expect(mockedMachine.beginNetworkControllerConnection).toHaveBeenCalledWith(
      'fluidnc.local',
      23,
      { mode: 'known_driver', driver: 'fluid_nc' },
    );
    expect(useMachineStore.getState()).toMatchObject({
      sessionState: 'ready',
      connectedPort: 'fluidnc.local:23',
      machineStatus: status,
      controllerConnectionChallenge: null,
      loading: false,
    });
    expect(mockedMachine.saveMachineProfile).toHaveBeenCalledWith({
      ...profile,
      connection_preference: {
        type: 'network',
        host: 'fluidnc.local',
        port: 23,
        controller_selection: { mode: 'known_driver', driver: 'fluid_nc' },
      },
    });
    expect(useMachineStore.getState().profiles[0].connection_preference).toEqual({
      type: 'network',
      host: 'fluidnc.local',
      port: 23,
      controller_selection: { mode: 'known_driver', driver: 'fluid_nc' },
    });
  });

  it('connectUsb uses the explicit Lihuiyu driver and preserves the USB endpoint', async () => {
    const device = {
      bus_id: '20',
      device_address: 7,
      port_numbers: [1, 3],
      vendor_id: 0x1a86,
      product_id: 0x5512,
      manufacturer: 'Lihuiyu Studio Labs',
      product: 'M2 Nano',
      serial_number: null,
      has_required_bulk_endpoints: true,
      driver: null,
      windows_driver_compatible: null,
    };
    const status = makeMachineStatus({ run_state: 'idle' });
    mockedMachine.beginUsbControllerConnection.mockResolvedValue({
      status: 'connected',
      session_state: 'ready',
      endpoint: {
        type: 'usb',
        device_id: 'usb-bus-20-ports-1.3',
        vendor_id: 0x1a86,
        product_id: 0x5512,
      },
      choice: {
        selection: { mode: 'known_driver', driver: 'lihuiyu' },
        driver: 'lihuiyu',
        source: 'known_driver_selection',
        detected_identity: {
          family: 'dsp',
          model: 'lihuiyu_m2_nano',
          firmware_identity: 'Lihuiyu M2-compatible controller',
          firmware_version: null,
          evidence: ['Recognized controller status'],
        },
        requires_experimental_mode: true,
        mismatch: false,
        override_scope: null,
        requires_experimental_compatibility_handshake: false,
      },
    });
    mockedMachine.getMachineStatus.mockResolvedValue(status);

    await useMachineStore.getState().connectUsb(device);

    expect(mockedMachine.beginUsbControllerConnection).toHaveBeenCalledWith(device, {
      mode: 'known_driver',
      driver: 'lihuiyu',
    });
    expect(useMachineStore.getState()).toMatchObject({
      sessionState: 'ready',
      connectedPort: 'usb-bus-20-ports-1.3 (1a86:5512)',
      machineStatus: status,
      controllerSelection: { mode: 'known_driver', driver: 'lihuiyu' },
      controllerConnectionChallenge: null,
      loading: false,
    });
  });

  it('keeps a backend controller-choice challenge without reporting a connection', async () => {
    mockedMachine.beginControllerConnection.mockResolvedValue({
      status: 'challenge',
      attempt_id: 'attempt-1',
      endpoint: {
        type: 'serial',
        port_name: '/dev/cu.usbserial-210',
        baud_rate: 115200,
      },
      detected_identity: null,
      resolution: {
        outcome: 'selection_required',
        override_update: { action: 'keep' },
      },
    });

    await useMachineStore
      .getState()
      .connect('/dev/cu.usbserial-210', 115200, { mode: 'auto_detect' });

    expect(useMachineStore.getState()).toMatchObject({
      sessionState: 'disconnected',
      connectedPort: null,
      loading: false,
      controllerSelection: { mode: 'auto_detect' },
      controllerConnectionChallenge: {
        status: 'challenge',
        attempt_id: 'attempt-1',
      },
    });
  });

  it('continues only the backend-issued challenge token and hydrates a resolved session', async () => {
    const status = makeMachineStatus({ run_state: 'idle' });
    useMachineStore.setState({
      controllerSelection: { mode: 'known_driver', driver: 'grbl' },
      controllerConnectionChallenge: {
        status: 'challenge',
        attempt_id: 'attempt-2',
        endpoint: {
          type: 'serial',
          port_name: '/dev/cu.usbserial-210',
          baud_rate: 115200,
        },
        detected_identity: null,
        resolution: {
          outcome: 'selection_required',
          override_update: { action: 'keep' },
        },
      },
    });
    mockedMachine.continueControllerConnection.mockResolvedValue({
      status: 'connected',
      session_state: 'ready',
      endpoint: {
        type: 'serial',
        port_name: '/dev/cu.usbserial-210',
        baud_rate: 115200,
      },
      choice: {
        selection: { mode: 'known_driver', driver: 'grbl' },
        driver: 'grbl',
        source: 'known_driver_selection',
        detected_identity: null,
        requires_experimental_mode: false,
        mismatch: false,
        override_scope: null,
        requires_experimental_compatibility_handshake: false,
      },
    });
    mockedMachine.getMachineStatus.mockResolvedValue(status);

    await useMachineStore.getState().continueControllerConnection();

    expect(mockedMachine.continueControllerConnection).toHaveBeenCalledWith(
      'attempt-2',
      { mode: 'known_driver', driver: 'grbl' },
      undefined,
    );
    expect(useMachineStore.getState()).toMatchObject({
      sessionState: 'ready',
      connectedPort: '/dev/cu.usbserial-210',
      machineStatus: status,
      controllerConnectionChallenge: null,
      loading: false,
    });
  });

  it('clears an expired backend challenge so the user can start a new connection', async () => {
    useMachineStore.setState({
      controllerConnectionChallenge: {
        status: 'challenge',
        attempt_id: 'expired-attempt',
        endpoint: {
          type: 'serial',
          port_name: '/dev/cu.usbserial-210',
          baud_rate: 115200,
        },
        detected_identity: null,
        resolution: {
          outcome: 'selection_required',
          override_update: { action: 'keep' },
        },
      },
    });
    mockedMachine.continueControllerConnection.mockRejectedValue(
      new Error('No controller connection decision is pending'),
    );

    await useMachineStore.getState().continueControllerConnection();

    expect(useMachineStore.getState().controllerConnectionChallenge).toBeNull();
    expect(useMachineStore.getState().loading).toBe(false);
  });

  it('hydrates an existing backend session after frontend reload', async () => {
    const status = makeMachineStatus({ run_state: 'alarm' });
    mockedMachine.getSessionState.mockResolvedValue('alarm');
    mockedMachine.getMachineStatus.mockResolvedValue(status);
    mockedMachine.getMachineCoordinatesValid.mockResolvedValue(true);

    await useMachineStore.getState().hydrateSession();

    expect(mockedMachine.getSessionState).toHaveBeenCalled();
    expect(mockedMachine.getMachineStatus).toHaveBeenCalled();
    expect(useMachineStore.getState()).toMatchObject({
      sessionState: 'alarm',
      machineStatus: status,
      machineCoordinatesValid: true,
    });
  });

  it('refreshStatus mirrors current-session machine coordinate validity', async () => {
    const status = makeMachineStatus({ run_state: 'idle' });
    mockedMachine.getMachineStatus.mockResolvedValue(status);
    mockedMachine.getMachineCoordinatesValid.mockResolvedValue(true);
    useMachineStore.setState({
      sessionState: 'ready',
      machineStatus: null,
      machineCoordinatesValid: false,
      error: null,
    });

    await useMachineStore.getState().refreshStatus();

    expect(mockedMachine.getMachineStatus).toHaveBeenCalled();
    expect(mockedMachine.getMachineCoordinatesValid).toHaveBeenCalled();
    expect(useMachineStore.getState()).toMatchObject({
      sessionState: 'ready',
      machineStatus: status,
      machineCoordinatesValid: true,
      error: null,
    });
  });

  it('connect hydrates an existing backend session when the API is already connected', async () => {
    const status = makeMachineStatus({ run_state: 'idle' });
    mockedMachine.beginControllerConnection.mockRejectedValue(
      new Error('Already connected. Disconnect first.'),
    );
    mockedMachine.getSessionState.mockResolvedValue('ready');
    mockedMachine.getMachineStatus.mockResolvedValue(status);
    mockedMachine.getMachineCoordinatesValid.mockResolvedValue(true);
    useMachineStore.setState({
      sessionState: 'disconnected',
      machineStatus: null,
      loading: false,
      error: null,
    });

    await useMachineStore.getState().connect('/dev/cu.usbserial-210', 115200);

    expect(mockedMachine.beginControllerConnection).toHaveBeenCalledWith(
      '/dev/cu.usbserial-210',
      115200,
      { mode: 'known_driver', driver: 'grbl' },
    );
    expect(mockedMachine.getSessionState).toHaveBeenCalled();
    expect(mockedMachine.getMachineStatus).toHaveBeenCalled();
    expect(useMachineStore.getState()).toMatchObject({
      sessionState: 'ready',
      machineStatus: status,
      machineCoordinatesValid: true,
      loading: false,
      error: null,
    });
  });

  it('loadProfiles hydrates activeProfileId from app settings', async () => {
    const profile = makeProfile({ id: 'prof-1', name: 'Hydrated Profile' });
    mockedMachine.getMachineProfiles.mockResolvedValue([profile]);
    mockedApp.getSettings.mockResolvedValue(makeSettings({ active_profile_id: 'prof-1' }));

    await useMachineStore.getState().loadProfiles();

    const state = useMachineStore.getState();
    expect(state.profiles).toEqual([profile]);
    expect(state.activeProfileId).toBe('prof-1');
  });

  it('connectCandidate populates connectedPort from the discovery candidate when available', async () => {
    mockedDiscovery.connectCandidate.mockResolvedValue('ready');
    useMachineStore.setState({
      discoveryState: {
        phase: 'completed',
        status_text: 'Done',
        candidates: [
          {
            id: 'cand-1',
            controller_family: 'gcode',
            controller_model: 'grbl',
            transport_kind: 'serial',
            identity: { display_name: 'GRBL', port_name: '/dev/ttyUSB0' },
            confidence: 0.9,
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
            product_tier: null,
            evidence_state: null,
            status_text: 'Ready',
          },
        ],
        scanned_serial_count: 1,
        scanned_tcp_count: 0,
        scanned_usb_count: 0,
        started_at: null,
        completed_at: null,
      },
    });

    await useMachineStore.getState().connectCandidate('cand-1');

    expect(useMachineStore.getState().connectedPort).toBe('/dev/ttyUSB0');
  });

  it('loadProfiles still updates profiles if app settings fetch fails', async () => {
    const profile = makeProfile({ id: 'prof-5', name: 'Profiles Only' });
    useMachineStore.setState({ activeProfileId: 'prof-5' });
    mockedMachine.getMachineProfiles.mockResolvedValue([profile]);
    mockedApp.getSettings.mockRejectedValue(new Error('settings offline'));

    await useMachineStore.getState().loadProfiles();

    const state = useMachineStore.getState();
    expect(state.profiles).toEqual([profile]);
    expect(state.activeProfileId).toBe('prof-5');
    expect(state.error).toBeNull();
  });

  it('saveProfile refreshes active profile and invalidates preview', async () => {
    const profile = makeProfile({ id: 'prof-2', name: 'Saved Profile' });
    mockedMachine.saveMachineProfile.mockResolvedValue(profile);
    mockedMachine.getMachineProfiles.mockResolvedValue([profile]);
    mockedApp.getSettings.mockResolvedValue(makeSettings({ active_profile_id: 'prof-2' }));
    const invalidate = vi.fn();
    usePreviewStore.setState({ invalidate });

    await useMachineStore.getState().saveProfile(profile);

    expect(useMachineStore.getState().activeProfileId).toBe('prof-2');
    expect(invalidate).toHaveBeenCalledTimes(1);
  });

  it.each([
    { defaultRate: 230400, expectedRate: 230400 },
    { defaultRate: 115200, expectedRate: 9600 },
  ])('saveProfile remembers $expectedRate baud after saving a $defaultRate default', async ({ defaultRate, expectedRate }) => {
    const serial = {
      type: 'serial',
      port_name: 'COM3',
      baud_rate: 9600,
      controller_selection: { mode: 'known_driver', driver: 'grbl' },
    } as const;
    const profile = makeProfile({ connection_preference: serial });
    const edit = { ...profile, name: 'Renamed', default_baud_rate: defaultRate };
    const expected = { ...edit, connection_preference: { ...serial, baud_rate: expectedRate } };
    useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id });
    mockedMachine.saveMachineProfile.mockResolvedValue(expected);
    mockedMachine.getMachineProfiles.mockResolvedValue([expected]);
    mockedApp.getSettings.mockResolvedValue(makeSettings({ active_profile_id: profile.id }));

    await useMachineStore.getState().saveProfile(edit);

    expect(mockedMachine.saveMachineProfile).toHaveBeenCalledWith(expected);
    expect(serial.baud_rate).toBe(9600);
  });

  it('saveProfile keeps network settings when editing the default baud rate', async () => {
    const profile = makeProfile({
      connection_preference: {
        type: 'network', host: 'fluidnc.local', port: 23,
        controller_selection: { mode: 'known_driver', driver: 'fluid_nc' },
      },
    });
    const edit = { ...profile, default_baud_rate: 230400 };
    useMachineStore.setState({ profiles: [profile] });
    mockedMachine.saveMachineProfile.mockResolvedValue(edit);
    mockedMachine.getMachineProfiles.mockResolvedValue([edit]);
    mockedApp.getSettings.mockResolvedValue(makeSettings());

    await useMachineStore.getState().saveProfile(edit);

    expect(mockedMachine.saveMachineProfile).toHaveBeenCalledWith(edit);
  });

  it('saveProfile does not invalidate preview for inactive profile edits', async () => {
    const profile = makeProfile({ id: 'prof-2', name: 'Inactive Profile' });
    useMachineStore.setState({ activeProfileId: 'prof-active' });
    mockedMachine.saveMachineProfile.mockResolvedValue(profile);
    mockedMachine.getMachineProfiles.mockResolvedValue([
      makeProfile({ ...profile, id: 'prof-active', name: 'Active Profile' }),
      profile,
    ]);
    mockedApp.getSettings.mockResolvedValue(makeSettings({ active_profile_id: 'prof-active' }));
    const invalidate = vi.fn();
    usePreviewStore.setState({ invalidate });

    await useMachineStore.getState().saveProfile(profile);

    expect(useMachineStore.getState().activeProfileId).toBe('prof-active');
    expect(invalidate).not.toHaveBeenCalled();
  });

  it('saveProfile refreshes camera store and clears stale frame when active profile camera changes', async () => {
    const profileA = makeProfile({ id: 'prof-1', name: 'Laser', selected_camera_id: 'cam-a' });
    const profileB = { ...profileA, selected_camera_id: 'cam-b' };
    const alignA = {
      transform: { scale: 0.2, rotation_deg: 0, translation_x: 10, translation_y: 20 },
      image_width_px: 640,
      image_height_px: 480,
      rmse_mm: 0.1,
      quality_score: 0.95,
      solved_at: '2026-04-17T00:00:00Z',
    };
    const alignB = {
      transform: { scale: 0.25, rotation_deg: 0, translation_x: 42, translation_y: 20 },
      image_width_px: 800,
      image_height_px: 600,
      rmse_mm: 0.1,
      quality_score: 0.98,
      solved_at: '2026-04-17T00:01:00Z',
    };
    const frameA = {
      handle_id: 'frame-cam-a',
      camera_id: 'cam-a',
      captured_at: '2026-04-17T00:00:00Z',
      width_px: 640,
      height_px: 480,
      media_type: 'image/png',
      file_path: '/tmp/frame-cam-a.png',
      data_url: 'data:image/png;base64,AAAA',
    };

    useMachineStore.setState({ profiles: [profileA], activeProfileId: 'prof-1' });
    useCameraStore.setState({
      selectedCameraId: 'cam-a',
      alignment: alignA,
      overlayState: {
        selected_camera_id: 'cam-a',
        frame: frameA,
        calibration: null,
        alignment: alignA,
        overlay_ready: true,
      },
      draftOverlayTransform: { scale: 0.2, rotation_deg: 0, translation_x: 25, translation_y: 20 },
      overlayDraftDirty: true,
    });

    mockedMachine.saveMachineProfile.mockResolvedValue(profileB);
    mockedMachine.getMachineProfiles.mockResolvedValue([profileB]);
    mockedApp.getSettings.mockResolvedValue(makeSettings({ active_profile_id: 'prof-1' }));

    const getAgentStateSpy = vi.spyOn(cameraService, 'getAgentState').mockResolvedValue({
      schema_version: 1,
      selected_camera_id: 'cam-b',
      frame: null,
      calibration: null,
      alignment: alignB,
      overlay_ready: false,
      frontend_bridge_connected: true,
      display: {
        overlay_visible: true,
        overlay_opacity: 0.65,
        draft_overlay_transform: null,
        draft_base_transform: null,
        draft_dirty: false,
        overlay_adjust_mode: false,
        effective_transform: null,
        status: 'no_frame',
      },
      latest_capture: null,
      latest_render: null,
    });
    const getCalibrationSpy = vi.spyOn(cameraService, 'getCalibration').mockResolvedValue(null);
    const getAlignmentSpy = vi.spyOn(cameraService, 'getAlignment').mockResolvedValue(alignB);

    try {
      await useMachineStore.getState().saveProfile(profileB);

      const cameraState = useCameraStore.getState();
      expect(cameraState.selectedCameraId).toBe('cam-b');
      expect(cameraState.overlayState?.selected_camera_id).toBe('cam-b');
      expect(cameraState.overlayState?.frame).toBeNull();
      expect(cameraState.overlayState?.overlay_ready).toBe(false);
      expect(cameraState.alignment).toEqual(alignB);
      expect(cameraState.draftOverlayTransform).toBeNull();
      expect(cameraState.overlayDraftDirty).toBe(false);
      expect(getAgentStateSpy).toHaveBeenCalledTimes(1);
      expect(getCalibrationSpy).toHaveBeenCalledTimes(1);
      expect(getAlignmentSpy).toHaveBeenCalledTimes(1);
    } finally {
      getAgentStateSpy.mockRestore();
      getCalibrationSpy.mockRestore();
      getAlignmentSpy.mockRestore();
    }
  });

  it('saveProfile preserves cached camera frame when active profile camera is unchanged', async () => {
    const profileA = makeProfile({ id: 'prof-1', name: 'Laser', selected_camera_id: 'cam-a' });
    const renamed = { ...profileA, name: 'Laser Renamed' };
    const frameA = {
      handle_id: 'frame-cam-a',
      camera_id: 'cam-a',
      captured_at: '2026-04-17T00:00:00Z',
      width_px: 640,
      height_px: 480,
      media_type: 'image/png',
      file_path: '/tmp/frame-cam-a.png',
      data_url: 'data:image/png;base64,AAAA',
    };

    useMachineStore.setState({ profiles: [profileA], activeProfileId: 'prof-1' });
    useCameraStore.setState({
      selectedCameraId: 'cam-a',
      overlayState: {
        selected_camera_id: 'cam-a',
        frame: frameA,
        calibration: null,
        alignment: null,
        overlay_ready: false,
      },
    });
    mockedMachine.saveMachineProfile.mockResolvedValue(renamed);
    mockedMachine.getMachineProfiles.mockResolvedValue([renamed]);
    mockedApp.getSettings.mockResolvedValue(makeSettings({ active_profile_id: 'prof-1' }));
    const getAgentStateSpy = vi.spyOn(cameraService, 'getAgentState');

    try {
      await useMachineStore.getState().saveProfile(renamed);

      expect(getAgentStateSpy).not.toHaveBeenCalled();
      expect(useCameraStore.getState().overlayState?.frame?.handle_id).toBe('frame-cam-a');
    } finally {
      getAgentStateSpy.mockRestore();
    }
  });

  it('setActiveProfile invalidates preview', async () => {
    mockedMachine.setActiveProfile.mockResolvedValue(undefined);
    const invalidate = vi.fn();
    const refreshDevices = vi.fn().mockResolvedValue(undefined);
    const refreshOverlayState = vi.fn().mockResolvedValue(undefined);
    const refreshCalibration = vi.fn().mockResolvedValue(undefined);
    const refreshAlignment = vi.fn().mockResolvedValue(undefined);
    usePreviewStore.setState({ invalidate });
    useCameraStore.setState({
      refreshDevices,
      refreshOverlayState,
      refreshCalibration,
      refreshAlignment,
    });

    await useMachineStore.getState().setActiveProfile('prof-3');

    expect(useMachineStore.getState().activeProfileId).toBe('prof-3');
    expect(refreshDevices).toHaveBeenCalledTimes(1);
    expect(refreshOverlayState).toHaveBeenCalledTimes(1);
    expect(refreshCalibration).toHaveBeenCalledTimes(1);
    expect(refreshAlignment).toHaveBeenCalledTimes(1);
    expect(invalidate).toHaveBeenCalledTimes(1);
  });

  it('setActiveProfile binds the open project so the workspace follows the active bed size', async () => {
    mockedMachine.setActiveProfile.mockResolvedValue(undefined);
    const bindMachineProfile = vi.fn().mockResolvedValue(undefined);
    const originalBindMachineProfile = useProjectStore.getState().bindMachineProfile;
    useProjectStore.setState({
      project: makeProject(),
      bindMachineProfile,
    });

    try {
      await useMachineStore.getState().setActiveProfile('prof-3');

      expect(bindMachineProfile).toHaveBeenCalledTimes(1);
    } finally {
      useProjectStore.setState({
        project: null,
        bindMachineProfile: originalBindMachineProfile,
      });
    }
  });

  it('adoptBslMachine sizes the open project to the new machine', async () => {
    const profile = makeProfile({ id: 'prof-bsl', name: 'Gweike G3' });
    mockedMachine.getMachineProfiles.mockResolvedValue([profile]);
    const bindMachineProfile = vi.fn().mockResolvedValue(undefined);
    const originalBindMachineProfile = useProjectStore.getState().bindMachineProfile;
    useProjectStore.setState({ project: makeProject(), bindMachineProfile });

    try {
      await useMachineStore.getState().adoptBslMachine(profile);

      expect(useMachineStore.getState().activeProfileId).toBe('prof-bsl');
      expect(bindMachineProfile).toHaveBeenCalledTimes(1);
    } finally {
      useProjectStore.setState({
        project: null,
        bindMachineProfile: originalBindMachineProfile,
      });
    }
  });

  it('deleteProfile does not invalidate preview for inactive profiles', async () => {
    useMachineStore.setState({ activeProfileId: 'prof-active' });
    mockedMachine.deleteMachineProfile.mockResolvedValue(undefined);
    mockedMachine.getMachineProfiles.mockResolvedValue([
      makeProfile({ id: 'prof-active', name: 'Active Profile' }),
    ]);
    mockedApp.getSettings.mockResolvedValue(makeSettings({ active_profile_id: 'prof-active' }));
    const invalidate = vi.fn();
    usePreviewStore.setState({ invalidate });

    await useMachineStore.getState().deleteProfile('prof-inactive');

    expect(useMachineStore.getState().activeProfileId).toBe('prof-active');
    expect(invalidate).not.toHaveBeenCalled();
  });

  it('bootstrapProfileFromCandidate syncs active profile and invalidates preview', async () => {
    const profile = makeProfile({ id: 'prof-4', name: 'Bootstrapped Profile' });
    mockedDiscovery.bootstrapProfile.mockResolvedValue(profile);
    mockedMachine.getMachineProfiles.mockResolvedValue([profile]);
    const invalidate = vi.fn();
    usePreviewStore.setState({ invalidate });

    await useMachineStore.getState().bootstrapProfileFromCandidate('candidate-1', 'Test');

    expect(useMachineStore.getState().activeProfileId).toBe('prof-4');
    expect(invalidate).toHaveBeenCalledTimes(1);
  });

  it('suppressed profile events are consumed once', () => {
    suppressProfileEvent('profile.saved', 'prof-1');

    expect(consumeSuppressedProfileEvent('profile.saved', 'prof-1')).toBe(true);
    expect(consumeSuppressedProfileEvent('profile.saved', 'prof-1')).toBe(false);
  });

  it('suppressed profile events do not swallow different profile ids', () => {
    suppressProfileEvent('profile.saved', 'prof-1');

    expect(consumeSuppressedProfileEvent('profile.saved', 'prof-2')).toBe(false);
    expect(consumeSuppressedProfileEvent('profile.saved', 'prof-1')).toBe(true);
  });

  // failed preflight must not leave a stale pass report that lets
  // Start flows proceed on old data.
  describe('runPreflight laser safety', () => {
    it('returns the fresh report on success and stores it', async () => {
      const passReport = {
        outcome: 'pass' as const,
        checks: [{ category: 'connection', description: 'ok', passed: true, message: '' }],
      };
      vi.mocked(machineService.runPreflightCheck).mockResolvedValue(passReport);

      const result = await useMachineStore.getState().runPreflight();

      expect(result).toEqual(passReport);
      expect(useMachineStore.getState().preflightReport).toEqual(passReport);
      expect(useMachineStore.getState().error).toBeNull();
    });

    it('clears a prior passing report and returns null when a later preflight fails', async () => {
      // Seed the store with a prior successful report, as the bug scenario requires.
      const passReport = {
        outcome: 'pass' as const,
        checks: [{ category: 'connection', description: 'ok', passed: true, message: '' }],
      };
      useMachineStore.setState({ preflightReport: passReport });

      vi.mocked(machineService.runPreflightCheck).mockRejectedValue(new Error('backend down'));

      const result = await useMachineStore.getState().runPreflight();

      expect(result).toBeNull();
      // Critical: no stale pass report survives a failed attempt.
      expect(useMachineStore.getState().preflightReport).toBeNull();
      expect(useMachineStore.getState().error).toBe('Error: backend down');
    });

    it('clears any prior report up-front even before the backend responds', async () => {
      const passReport = {
        outcome: 'pass' as const,
        checks: [{ category: 'connection', description: 'ok', passed: true, message: '' }],
      };
      useMachineStore.setState({ preflightReport: passReport });

      let resolveReport: (
        report: Awaited<ReturnType<typeof machineService.runPreflightCheck>>,
      ) => void = () => {};
      vi.mocked(machineService.runPreflightCheck).mockImplementation(
        () =>
          new Promise((r) => {
            resolveReport = r;
          }),
      );

      const pending = useMachineStore.getState().runPreflight();

      // Snapshot while the request is still in-flight: stale report must already be gone.
      expect(useMachineStore.getState().preflightReport).toBeNull();

      const failReport = {
        outcome: 'fail' as const,
        checks: [{ category: 'connection', description: 'no', passed: false, message: 'no' }],
      };
      resolveReport(failReport);
      await pending;
    });
  });

  it('keeps an unconfirmed Stop on screen until a later Stop is confirmed', async () => {
    const warnings = () => useNotificationStore.getState().notifications
      .filter((notification) => notification.message.includes('physical emergency stop'));
    useNotificationStore.setState({ notifications: [] });
    useMachineStore.setState({ jobProgress: makeJobProgress({ state: 'running' }) });
    mockedMachine.cancelJob.mockRejectedValue(
      '[emergency_stop_unconfirmed] No answer. Use the physical emergency stop.',
    );

    await useMachineStore.getState().cancelJob();
    await useMachineStore.getState().cancelJob();

    // One warning, however often Stop is pressed. The job is still there.
    expect(warnings()).toHaveLength(1);
    expect(warnings()[0]).toMatchObject({ type: 'error' });
    expect(useMachineStore.getState().jobProgress).not.toBeNull();

    mockedMachine.cancelJob.mockResolvedValue(undefined);
    await useMachineStore.getState().cancelJob();
    expect(warnings()).toHaveLength(0);
  });

  it('cancelJob keeps jobProgress so polling can show the cancelled terminal state', async () => {
    const progress = makeJobProgress({ state: 'running' });
    mockedMachine.cancelJob.mockResolvedValue(undefined);
    useMachineStore.setState({ jobProgress: progress, error: 'stale error' });

    await useMachineStore.getState().cancelJob();

    // useMachinePolling owns terminal-state cleanup (3s display window);
    // cancelJob must not blank the progress bar out from under it.
    expect(useMachineStore.getState().jobProgress).toBe(progress);
    expect(useMachineStore.getState().error).toBeNull();
  });

  it('disconnect clears connectedPort along with session state', async () => {
    mockedMachine.disconnect.mockResolvedValue(undefined);
    useMachineStore.setState({
      sessionState: 'ready',
      connectedPort: '/dev/cu.usbserial-210',
      machineStatus: makeMachineStatus({ run_state: 'idle' }),
      jobProgress: null,
      connectionPreview: false,
    });

    await useMachineStore.getState().disconnect();

    expect(useMachineStore.getState()).toMatchObject({
      sessionState: 'disconnected',
      connectedPort: null,
      machineStatus: null,
      jobProgress: null,
      error: null,
    });
  });

  it('startJob leaves serial numbers alone: they step when the job completes', async () => {
    const advanceAutoVariableText = vi.fn().mockResolvedValue(true);
    useProjectStore.setState({
      ...useProjectStore.getState(),
      advanceAutoVariableText,
    });
    mockedMachine.startJob.mockResolvedValue({
      state: 'running',
      sent_lines: 0,
      total_lines: 0,
      percent_complete: 0,
    });

    await useMachineStore.getState().startJob();

    expect(mockedMachine.startJob).toHaveBeenCalledOnce();
    expect(advanceAutoVariableText).not.toHaveBeenCalled();
  });
});
