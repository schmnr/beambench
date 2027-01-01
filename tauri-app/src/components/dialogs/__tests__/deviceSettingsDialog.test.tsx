import { describe, it, expect, vi, afterEach, beforeEach } from 'vitest';
import { act, render, screen, cleanup, fireEvent, waitFor, within } from '@testing-library/react';
import { OnboardingHost } from '../LaserOnboardingDialog';
import { useOnboardingStore } from '../../../stores/onboardingStore';
import { DeviceSettingsDialog } from '../DeviceSettingsDialog';
import { MachineProfileDialog } from '../../machine/MachineProfileDialog';
import i18n from '../../../i18n';
import { useMachineStore } from '../../../stores/machineStore';
import { useNotificationStore } from '../../../stores/notificationStore';
import { useAppStore } from '../../../stores/appStore';
import { useRemoteHostStore } from '../../../stores/remoteHostStore';
import type { DiscoveryCandidate, MachineProfile } from '../../../types/machine';
import { xtoolM1DefaultHost } from '../../../utils/controllerConnection';
import { atomstackPresetCases } from '../../../test-utils/atomstackPresets';
import { makeAppSettings, makeMachineStatus } from '../../../test-utils/projectFixtures';
import { STATE_TONE_DOT_CLASS } from '../../machine/stateColors';
import { chooseOption, chooseOptionByValue, optionLabels, selectedOptionLabel, selectedOptionValue } from '../../../test-utils/selectHelpers';

const mockInvoke = vi.fn().mockResolvedValue(null);
const mockOpen = vi.fn().mockResolvedValue(null);
const mockSave = vi.fn().mockResolvedValue(null);
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => mockInvoke(...args) }));
vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn().mockReturnValue(new Promise(() => {})),
}));
vi.mock('@tauri-apps/plugin-dialog', () => ({
  open: (...args: unknown[]) => mockOpen(...args),
  save: (...args: unknown[]) => mockSave(...args),
}));

const initialMachineState = useMachineStore.getState();
const initialNotificationState = useNotificationStore.getState();
const initialAppState = useAppStore.getState();

/** A BSL board this computer can read, as the scanner lists it. */
function bslCandidate(id: string, usbPath: string): DiscoveryCandidate {
  return {
    id, controller_family: 'galvo', controller_model: 'bsl', transport_kind: 'usb_packet',
    identity: { display_name: 'BSL galvo laser (USB)', vendor_id: 0x04b4, product_id: 0x1004,
      product: 'SEA-LASER', usb_path: usbPath },
    confidence: 1, product_tier: 'experimental', evidence_state: 'hardware_observed',
    status_text: '', unsupported_reason: null, capabilities: {
      can_home: false, can_jog: false, can_jog_continuous: false, can_unlock: false,
      can_pause_resume: false, can_set_origin: false, can_frame: false, can_run_job: false,
      reports_absolute_position: false, can_manual_fire: false, can_adjust_overrides: false,
      supports_rotary: false, supports_cylinder: false, supports_camera_alignment: false,
    },
  } as DiscoveryCandidate;
}

function makeProfile(overrides: Partial<MachineProfile> = {}): MachineProfile {
  return {
    id: 'prof-1',
    name: 'Test Machine',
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
    use_g0_for_overscan: true,
    scanning_offsets: [],
    enable_scanning_offset: false,
    dot_width_mm: 0,
    enable_dot_width: false,
    rotary_enabled: false,
    rotary_type: 'roller',
    rotary_axis: 'y',
    rotary_mm_per_rotation: 50,
    rotary_roller_diameter_mm: 16,
    rotary_object_diameter_mm: 75,
    rotary_reverse_direction: false,
    ...overrides,
  };
}

beforeEach(() => {
  useRemoteHostStore.setState({ enabled: false, busy: false });
  mockInvoke.mockReset();
  mockInvoke.mockResolvedValue(null);
  mockOpen.mockReset();
  mockOpen.mockResolvedValue(null);
  mockSave.mockReset();
  mockSave.mockResolvedValue(null);
});

afterEach(() => {
  cleanup();
  useRemoteHostStore.setState({ enabled: false, busy: false });
  useMachineStore.setState(initialMachineState, true);
  useNotificationStore.setState(initialNotificationState, true);
  useAppStore.setState(initialAppState, true);
  mockInvoke.mockClear();
});

describe('DeviceSettingsDialog', () => {
  it('keeps Devices open on wizard Escape and reuses it for known controller setup', async () => {
    const onClose = vi.fn();
    const board = {
      bus_id: '1', port_numbers: [2], device_address: 7, vendor_id: 0x1a86, product_id: 0x5512,
      manufacturer: null, product: 'CH341 USB', driver: null, serial_number: null,
      has_required_bulk_endpoints: true, windows_driver_compatible: true,
    };
    const connectUsb = vi.fn();
    useMachineStore.setState({
      connectUsb,
      refreshPorts: vi.fn().mockResolvedValue(undefined),
      refreshLihuiyuUsbDevices: async () => {
        useMachineStore.setState({ availableLihuiyuUsbDevices: [{ ...board, port_numbers: [1] }, board] });
      },
      loading: false, refreshDiscoveryState: vi.fn().mockResolvedValue(undefined),
      discoveryState: {
        phase: 'completed', status_text: '', started_at: null, completed_at: null,
        scanned_serial_count: 0, scanned_tcp_count: 0, scanned_usb_count: 0, candidates: [],
      },
    });
    mockInvoke.mockImplementation(async (command) => {
      if (command === 'onboarding_capture_baseline') return 0;
      if (command === 'onboarding_capture_attached') return {
        tier: 'known_protocol', summary_code: 'onboarding.triage.known_protocol',
        matched_adapter: 'lihuiyu_m2_nano',
        diff: {
          usb_devices: [{ ...board, known_hint: 'lihuiyu_ch341' }], serial_ports: [], network_interfaces: [], cameras: [],
        },
        probe_transcript: [],
      };
      return command === 'get_machine_profiles' ? [] : null;
    });
    render(<OnboardingHost><DeviceSettingsDialog onClose={onClose} initialTab="discovery" /></OnboardingHost>);
    const launch = await screen.findByTestId('discovery-tab-laser-not-listed');
    fireEvent.click(launch);
    fireEvent.keyDown(screen.getByTestId('onboarding-scan-before-btn'), { key: 'Escape' });
    expect(screen.queryByTestId('laser-onboarding-dialog')).toBeNull();
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.click(launch);
    fireEvent.click(screen.getByTestId('onboarding-scan-before-btn'));
    fireEvent.click(await screen.findByTestId('onboarding-scan-after-btn'));
    fireEvent.click(await screen.findByTestId('onboarding-setup-known-btn'));
    expect(screen.getByTestId('tab-connection').getAttribute('aria-selected')).toBe('true');
    expect(screen.getAllByTestId('device-settings-dialog')).toHaveLength(1);
    expect(screen.queryByTestId('laser-onboarding-dialog')).toBeNull();
    expect(onClose).not.toHaveBeenCalled();
    expect(connectUsb).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole('button', { name: 'Connect' }));
    expect(connectUsb).toHaveBeenCalledExactlyOnceWith(board);
  });

  it('sets up the confirmed port and rate instead of reconnecting the saved profile', async () => {
    const port = (port_name: string) => ({
      port_name, vid: 0x1a86, pid: 0x7523, manufacturer: 'WCH', description: 'USB Serial',
    });
    const profile = makeProfile({
      connection_preference: {
        type: 'serial', port_name: 'COM3', baud_rate: 115200,
        controller_selection: { mode: 'known_driver', driver: 'grbl' },
      },
    });
    const connect = vi.fn();
    const refreshPorts = vi.fn().mockImplementation(async () => {
      useMachineStore.setState({ availablePorts: [port('COM3')] });
    });
    useMachineStore.setState({
      loading: false, profiles: [profile], activeProfileId: profile.id,
      sessionState: 'disconnected', connectedPort: null, connect, refreshPorts,
    });
    const diff = { usb_devices: [], cameras: [], network_interfaces: [], serial_ports: [port('COM4'), port('COM5')] };
    mockInvoke.mockImplementation(async (command) => {
      if (command === 'onboarding_capture_baseline') return 1;
      if (command === 'onboarding_capture_attached') return {
        diff, tier: 'known_transport_needs_review', summary_code: 'onboarding.triage.serial_needs_probe', probe_transcript: [],
      };
      if (command === 'onboarding_run_safe_probe') return {
        diff, tier: 'known_protocol', summary_code: 'onboarding.triage.known_protocol', matched_adapter: 'marlin',
        probe_transcript: [{ baud: 115200, outcome: 'silent' }, { baud: 250000, outcome: 'recognized' }],
      };
      return null;
    });
    render(<OnboardingHost><DeviceSettingsDialog onClose={vi.fn()} /></OnboardingHost>);
    const click = async (id: string) => {
      const button = await screen.findByTestId(id);
      await act(async () => { fireEvent.click(button); });
    };
    await click('connection-tab-laser-not-listed');
    await click('onboarding-scan-before-btn');
    await click('onboarding-scan-after-btn');
    await click('onboarding-port');
    fireEvent.click(screen.getByRole('option', { name: 'COM5' }));
    await click('onboarding-ask-laser-btn');
    await click('onboarding-setup-known-btn');
    const button = screen.getByRole('button', { name: 'Connect' }) as HTMLButtonElement;
    expect(refreshPorts).toHaveBeenCalledTimes(2);
    expect(button.disabled).toBe(true);
    act(() => useMachineStore.setState({ availablePorts: [{ ...port('COM5'), vid: 123 }] }));
    expect(button.disabled).toBe(true);
    act(() => useMachineStore.setState({ availablePorts: [port('COM3'), port('COM4'), port('COM5')] }));
    expect(selectedOptionValue('Port')).toBe('COM5');
    expect(selectedOptionValue('Baud Rate')).toBe('250000');
    expect(selectedOptionValue('Controller')).toBe('marlin');
    expect(connect).not.toHaveBeenCalled();
    fireEvent.click(button);
    expect(connect).toHaveBeenCalledExactlyOnceWith('COM5', 250000);
  });

  function openProfileEditor(editor: 'machine' | 'profiles' | 'standalone', profile: MachineProfile) {
    const saveProfile = vi.fn().mockResolvedValue(undefined);
    useMachineStore.setState({
      profiles: [profile], activeProfileId: profile.id, saveProfile,
      loadProfiles: vi.fn().mockResolvedValue(undefined),
    });
    useAppStore.setState({ settings: makeAppSettings({ display_unit: 'mm', speed_time_unit: 'seconds' }) });
    if (editor === 'standalone') {
      render(<MachineProfileDialog onClose={vi.fn()} />);
    } else {
      render(<DeviceSettingsDialog onClose={vi.fn()} />);
      fireEvent.click(screen.getByTestId(`tab-${editor}`));
    }
    if (editor !== 'machine') fireEvent.click(screen.getByText(profile.name));
    return saveProfile;
  }

  it.each(['machine', 'profiles', 'standalone'] as const)(
    'steps and saves the X1 Ultra bed without truncating its height in the %s editor',
    async (editor) => {
      const profile = makeProfile({
        preset_id: 'acmer_x1_ultra_120w', bed_width_mm: 1250, bed_height_mm: 2450,
      });
      const saveProfile = openProfileEditor(editor, profile);
      const prefix = editor === 'machine' ? 'Bed ' : '';
      const heightLabel = `${prefix}Height (mm)`;
      const height = await screen.findByRole('spinbutton', { name: heightLabel }) as HTMLInputElement;
      expect(height.valueAsNumber).toBe(2450);
      expect(height.checkValidity()).toBe(true);
      expect((screen.getByRole('button', { name: `Increase ${heightLabel}` }) as HTMLButtonElement).disabled).toBe(false);
      fireEvent.click(screen.getByRole('button', { name: `Decrease ${heightLabel}` }));
      expect(height.valueAsNumber).toBe(2449);
      expect(height.max).toBe('3000');
      expect((screen.getByLabelText(`${prefix}Width (mm)`) as HTMLInputElement).max).toBe('3000');
      fireEvent.click(editor === 'machine'
        ? screen.getByTestId('machine-save-btn')
        : screen.getByRole('button', { name: 'Save' }));
      await waitFor(() => expect(saveProfile).toHaveBeenCalledWith(
        expect.objectContaining({ bed_width_mm: 1250, bed_height_mm: 2449 }),
      ));
    },
  );

  it.each(['machine', 'profiles', 'standalone'] as const)(
    'steps and saves a galvo profile speed above the gantry range in the %s editor',
    async (editor) => {
      const profile = makeProfile({
        firmware_type: 'offline',
        max_speed_mm_min: 60_000,
        galvo: {
          field_width_mm: 100, field_height_mm: 100, swap_xy: false, flip_x: false, flip_y: false,
          sources: [{ id: 'fiber', kind: 'fiber' }],
        },
      });
      const saveProfile = openProfileEditor(editor, profile);
      expect(screen.queryByTestId('tab-grbl')).toBeNull();
      expect(screen.queryByTestId('rotary-settings')).toBeNull();
      expect(screen.queryByText(/S Value Max|Use G0 for overscan/i)).toBeNull();

      const speed = await screen.findByRole('spinbutton', { name: 'Max Speed (mm/sec)' }) as HTMLInputElement;
      expect(speed.valueAsNumber).toBe(1000);
      for (const label of ['Air Command', 'Air On G-code', 'Air Off G-code', 'Air Delay (ms)']) {
        expect(screen.queryByLabelText(label)).toBeNull();
      }
      fireEvent.click(screen.getByRole('button', { name: 'Decrease Max Speed (mm/sec)' }));
      expect(speed.valueAsNumber).toBe(999);
      const increase = screen.getByRole('button', { name: 'Increase Max Speed (mm/sec)' });
      fireEvent.click(increase);
      fireEvent.click(increase);
      expect(speed.valueAsNumber).toBe(1001);
      const save = editor === 'machine'
        ? screen.getByTestId('machine-save-btn')
        : screen.getByRole('button', { name: 'Save' });
      fireEvent.click(save);
      await waitFor(() => {
        expect(saveProfile).toHaveBeenCalledWith(expect.objectContaining({ max_speed_mm_min: 60_060 }));
      });
    },
  );

  it('replaces local connection controls in remote mode and permits an explicit local switch', async () => {
    useRemoteHostStore.setState({ enabled: true });
    await act(async () => { render(<DeviceSettingsDialog onClose={vi.fn()} />); });
    expect(screen.getByText('Use the Laser panel to control the remote host.')).toBeDefined();
    expect(screen.queryByRole('button', { name: 'Connect' })).toBeNull();
    expect(mockInvoke.mock.calls.some(([command]) => command === 'begin_controller_connection')).toBe(false);

    await act(async () => {
      await chooseOption('Laser connection', 'This computer');
    });
    expect(useRemoteHostStore.getState().enabled).toBe(false);
    expect(await screen.findByRole('button', { name: 'Connect' })).toBeDefined();
    expect(screen.queryByText('Use the Laser panel to control the remote host.')).toBeNull();
    expect(mockInvoke.mock.calls.some(([command]) => command === 'begin_controller_connection')).toBe(false);
  });

  it('keeps the destination fixed during a remote request', async () => {
    useRemoteHostStore.setState({ enabled: true, busy: true });
    await act(async () => { render(<DeviceSettingsDialog onClose={vi.fn()} />); });
    expect((screen.getByRole('combobox', { name: 'Laser connection' }) as HTMLButtonElement).disabled).toBe(true);
    expect(screen.queryByRole('button', { name: 'Connect' })).toBeNull();
  });

  it('converts bed limits and speed bounds on the Machine tab in inches mode', async () => {
    useMachineStore.setState({
      profiles: [makeProfile()],
      activeProfileId: 'prof-1',
    });
    useAppStore.setState({
      settings: { display_unit: 'inches', speed_time_unit: 'minutes' } as never,
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('tab-machine'));

    const maxSpeed = (await screen.findByLabelText('Max Speed (in/min)')) as HTMLInputElement;
    for (const label of ['Bed Width (in)', 'Bed Height (in)']) {
      expect(Number((screen.getByLabelText(label) as HTMLInputElement).max)).toBeCloseTo(3000 / 25.4);
    }
    // 3000 mm/min -> 118.1 in/min
    expect(maxSpeed.value).toBe('118.1');
    // Bounds must be converted too: 100 mm/min -> 3.9 in/min, 50000 mm/min -> 1968.5 in/min.
    // Raw mm/min bounds would clamp typed inch values incorrectly.
    expect(maxSpeed.min).toBe('3.9');
    expect(maxSpeed.max).toBe('1968.5');
  });

  it('renders 4 tabs (Connection, Machine, GRBL Settings, Controller Info)', async () => {
    const onClose = vi.fn();
    render(<DeviceSettingsDialog onClose={onClose} />);

    // Wait for the ConnectionTab's useEffect (refreshPorts) to settle so the
    // async state update doesn't fire outside act().
    await waitFor(() => {
      expect(screen.getByTestId('connection-tab')).toBeDefined();
    });

    expect(screen.getByTestId('tab-connection')).toBeDefined();
    expect(screen.getByTestId('tab-machine')).toBeDefined();
    expect(screen.getByTestId('tab-grbl')).toBeDefined();
    expect(screen.getByTestId('tab-controller')).toBeDefined();
  });

  it.each([
    ['ready', 'alarm', 'alarm'],
    ['ready', 'hold', 'paused'],
    ['running', 'door', 'paused'],
    ['ready', 'idle', 'ready'],
    ['ready', 'jog', 'running'],
    ['connecting', null, 'busy'],
  ] as const)('colours the connection state dot like the top bar for session %s / run %s (%s)', async (sessionState, runState, tone) => {
    act(() => {
      useMachineStore.setState({
        sessionState,
        machineStatus: runState ? makeMachineStatus({ run_state: runState }) : null,
      });
    });
    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    const dot = await screen.findByTestId('device-settings-connection-dot');
    expect(dot.className.split(/\s+/)).toEqual(expect.arrayContaining(STATE_TONE_DOT_CLASS[tone].split(' ')));
  });

  it('names the run state beside the connection dot while a ready machine jogs', async () => {
    act(() => {
      useMachineStore.setState({ sessionState: 'ready', machineStatus: makeMachineStatus({ run_state: 'jog' }) });
    });
    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    const dot = await screen.findByTestId('device-settings-connection-dot');
    expect(dot.parentElement?.textContent).toBe('Jog');
  });

  it('keeps an actionable connection error visible in the Connection tab', async () => {
    render(<DeviceSettingsDialog onClose={vi.fn()} />);

    await waitFor(() => {
      expect(screen.getByTestId('connection-tab')).toBeDefined();
    });

    act(() => {
      useMachineStore.setState({
        error:
          'transport error: [serial_port_unavailable] Could not open COM5: Accès refusé. The port may be in use by another application or the controller may have been disconnected.',
      });
    });

    expect(screen.getByTestId('device-settings-connection-error').textContent).toBe(
      'Could not open COM5. Another application may be using this port, or the controller may have been disconnected. Close other laser or serial software, reconnect the controller, and try again.',
    );
  });

  it('GRBL tab calls getGrblSettings on mount', async () => {
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'get_grbl_settings') {
        return Promise.resolve({ $0: '10', $1: '25' });
      }
      return Promise.resolve(null);
    });

    const onClose = vi.fn();
    render(<DeviceSettingsDialog onClose={onClose} />);

    // Switch to GRBL tab
    fireEvent.click(screen.getByTestId('tab-grbl'));

    await waitFor(() => {
      const grblCalls = mockInvoke.mock.calls.filter(
        (call: unknown[]) => call[0] === 'get_grbl_settings',
      );
      expect(grblCalls.length).toBeGreaterThanOrEqual(1);
    });
  });

  it('Machine tab save calls saveMachineProfile', async () => {
    const testProfile = makeProfile();

    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'save_machine_profile') {
        return Promise.resolve(testProfile);
      }
      if (cmd === 'get_machine_profiles') {
        return Promise.resolve([testProfile]);
      }
      return Promise.resolve(null);
    });

    useMachineStore.setState({
      profiles: [testProfile],
      activeProfileId: 'prof-1',
    });

    const onClose = vi.fn();
    render(<DeviceSettingsDialog onClose={onClose} />);

    // Switch to Machine tab
    fireEvent.click(screen.getByTestId('tab-machine'));

    // Wait for the Machine tab content to render with the profile
    await waitFor(() => {
      expect(screen.getByTestId('machine-save-btn')).toBeDefined();
    });

    // Click Save
    fireEvent.click(screen.getByTestId('machine-save-btn'));

    await waitFor(() => {
      const saveCalls = mockInvoke.mock.calls.filter(
        (call: unknown[]) => call[0] === 'save_machine_profile',
      );
      expect(saveCalls.length).toBeGreaterThanOrEqual(1);
    });
  });

  it('Machine tab exposes persisted origin and keeps unsupported offset/swap controls hidden', async () => {
    const testProfile = makeProfile();

    useMachineStore.setState({
      profiles: [testProfile],
      activeProfileId: 'prof-1',
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('tab-machine'));

    await waitFor(() => {
      expect(screen.getByTestId('machine-save-btn')).toBeDefined();
    });

    expect(screen.getByText('Origin')).toBeDefined();
    expect(screen.queryByText('Enable Laser Offset')).toBeNull();
    expect(screen.queryByText('Swap X/Y')).toBeNull();
    expect(screen.queryByText('Laser Offset X (mm)')).toBeNull();
    expect(screen.queryByText('Laser Offset Y (mm)')).toBeNull();
  });

  it('reverting speed units to the app default leaves a clean machine profile', async () => {
    const onClose = vi.fn();
    useMachineStore.setState({ profiles: [makeProfile()], activeProfileId: 'prof-1' });
    render(<DeviceSettingsDialog onClose={onClose} />);
    fireEvent.click(screen.getByTestId('tab-machine'));
    await screen.findByRole('combobox', { name: 'Speed Time Unit' });
    await chooseOptionByValue('Speed Time Unit', 'seconds');
    await chooseOptionByValue('Speed Time Unit', '');
    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
    expect(screen.queryByText('Save machine profile changes before closing?')).toBeNull();
  });

  it('prompts to save dirty Machine tab profile edits before closing', async () => {
    const testProfile = makeProfile({ origin: 'top_left' });
    const saveProfile = vi.fn().mockResolvedValue(undefined);
    const onClose = vi.fn();

    useMachineStore.setState({
      profiles: [testProfile],
      activeProfileId: 'prof-1',
      saveProfile,
    });

    render(<DeviceSettingsDialog onClose={onClose} />);
    fireEvent.click(screen.getByTestId('tab-machine'));

    await waitFor(() => {
      expect(screen.getByTestId('machine-save-btn')).toBeDefined();
    });

    await chooseOptionByValue('Origin', 'bottom_left');

    await waitFor(() => {
      expect(selectedOptionValue('Origin')).toBe('bottom_left');
    });

    fireEvent.click(screen.getByRole('button', { name: 'Close' }));

    expect(screen.getByText('Save machine profile changes before closing?')).toBeDefined();
    expect(onClose).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole('button', { name: 'Save & Close' }));

    await waitFor(() => {
      expect(saveProfile).toHaveBeenCalledWith(expect.objectContaining({ origin: 'bottom_left' }));
      expect(onClose).toHaveBeenCalledTimes(1);
    });
  });

  it('Machine tab renders output policy toggles', async () => {
    const testProfile = makeProfile({
      use_constant_power: false,
      emit_s_every_g1: false,
      use_g0_for_overscan: false,
    });

    useMachineStore.setState({
      profiles: [testProfile],
      activeProfileId: 'prof-1',
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('tab-machine'));

    await waitFor(() => {
      expect(screen.getByText('Output policy')).toBeDefined();
    });

    expect(screen.getByText('Constant Power (M3)')).toBeDefined();
    expect(screen.getByText('Emit S on Every G1')).toBeDefined();
    expect(screen.getByText('S-value Max')).toBeDefined();
    expect(screen.getByText('Use G0 for Overscan')).toBeDefined();
  });

  it('configures and saves rotary attachment settings without showing them until enabled', async () => {
    const testProfile = makeProfile();
    const saveProfile = vi.fn().mockResolvedValue(undefined);
    useMachineStore.setState({
      profiles: [testProfile],
      activeProfileId: 'prof-1',
      saveProfile,
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} initialTab="machine" />);

    await waitFor(() => {
      expect(screen.getByText('Rotary attachment')).toBeDefined();
    });
    expect(screen.queryByLabelText('Travel per Rotation (mm)')).toBeNull();

    fireEvent.click(screen.getByRole('checkbox', { name: 'Enable Rotary Mode' }));

    expect(screen.getByLabelText('Travel per Rotation (mm)')).toBeDefined();
    await chooseOptionByValue('Rotary Type', 'chuck');
    await chooseOptionByValue('Rotary Axis', 'z');
    fireEvent.change(screen.getByLabelText('Object Diameter (mm)'), { target: { value: '80' } });
    fireEvent.click(screen.getByRole('checkbox', { name: 'Reverse Rotary Direction' }));
    fireEvent.click(screen.getByTestId('machine-save-btn'));

    await waitFor(() => {
      expect(saveProfile).toHaveBeenCalledWith(
        expect.objectContaining({
          rotary_enabled: true,
          rotary_type: 'chuck',
          rotary_axis: 'z',
          rotary_object_diameter_mm: 80,
          rotary_reverse_direction: true,
        }),
      );
    });
  });

  it('configures and saves galvo rotary strip-splitting settings for BSL and JCZ profiles', async () => {
    const bslProfile = makeProfile({
      firmware_type: 'bsl',
      galvo: {
        field_width_mm: 140,
        field_height_mm: 140,
        swap_xy: false,
        flip_x: false,
        flip_y: false,
        sources: [{ id: 'fiber', kind: 'fiber' }],
      },
    });
    const saveProfile = vi.fn().mockResolvedValue(undefined);
    useMachineStore.setState({
      profiles: [bslProfile],
      activeProfileId: 'prof-1',
      saveProfile,
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} initialTab="machine" />);

    await waitFor(() => {
      expect(screen.getByTestId('rotary-settings')).toBeDefined();
    });
    fireEvent.click(screen.getByRole('checkbox', { name: 'Enable Rotary Mode' }));

    expect(screen.getByLabelText('Steps per Rotation')).toBeDefined();
    expect(screen.getByLabelText('Strip Width (mm)')).toBeDefined();
    expect(screen.queryByLabelText('Rotary Axis')).toBeNull();

    fireEvent.change(screen.getByLabelText('Steps per Rotation'), { target: { value: '6400' } });
    fireEvent.change(screen.getByLabelText('Strip Width (mm)'), { target: { value: '8' } });
    fireEvent.click(screen.getByRole('checkbox', { name: 'Object Lies Front-to-Back (Slice Along X)' }));
    fireEvent.click(screen.getByTestId('machine-save-btn'));

    await waitFor(() => {
      expect(saveProfile).toHaveBeenCalledWith(
        expect.objectContaining({
          rotary_enabled: true,
          galvo_rotary_steps_per_rotation: 6400,
          galvo_rotary_strip_width_mm: 8,
          galvo_rotary_front_to_back: true,
        }),
      );
    });
  });

  it('Machine tab renders calibration section with dot width and scanning offset', async () => {
    const testProfile = makeProfile({
      enable_dot_width: true,
      dot_width_mm: 0.1,
      enable_scanning_offset: true,
      scanning_offsets: [{ speed_mm_min: 1000, offset_mm: 0.1 }],
    });

    useMachineStore.setState({
      profiles: [testProfile],
      activeProfileId: 'prof-1',
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('tab-machine'));

    await waitFor(() => {
      expect(screen.getAllByText('Calibration').length).toBeGreaterThan(0);
    });

    const scrollRegion = screen.getByTestId('device-settings-scroll-region');
    expect(scrollRegion.classList.contains('scrollbar-safe-edge')).toBe(true);
    const dotWidthToggle = screen.getByRole('checkbox', { name: 'Enable Dot Width Correction' });
    expect((dotWidthToggle as HTMLInputElement).checked).toBe(true);
    expect(screen.getByText('Dot Width (mm)')).toBeDefined();
    expect(screen.getByText('Enable Scanning Offset')).toBeDefined();
    expect(screen.getByTestId('scanning-offset-table')).toBeDefined();

    fireEvent.click(dotWidthToggle.closest('label')!);

    expect((dotWidthToggle as HTMLInputElement).checked).toBe(false);
    expect(screen.queryByText('Dot Width (mm)')).toBeNull();
  });

  it('Profiles tab imports with no selection, refreshes and selects without activating', async () => {
    const importedProfile = makeProfile({ id: 'device-imported-1', name: 'Device Shared Profile' });
    // The first refresh opens an empty list. The next must publish the
    // imported profile or the editor correctly clears a missing selection.
    const loadProfiles = vi.fn().mockResolvedValueOnce(undefined).mockImplementation(async () => {
      useMachineStore.setState({ profiles: [importedProfile] });
    });
    const setActiveProfile = vi.fn().mockResolvedValue(undefined);
    useMachineStore.setState({
      profiles: [],
      activeProfileId: null,
      loadProfiles,
      saveProfile: vi.fn().mockResolvedValue(undefined),
      deleteProfile: vi.fn().mockResolvedValue(undefined),
      setActiveProfile,
    });
    mockOpen.mockResolvedValue('/tmp/device-shared.bbprofile');
    mockInvoke.mockImplementation((command: string) =>
      command === 'import_machine_profile'
        ? Promise.resolve(importedProfile)
        : Promise.resolve(null),
    );

    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('tab-profiles'));

    expect((screen.getByRole('button', { name: 'Export' }) as HTMLButtonElement).disabled).toBe(
      true,
    );
    fireEvent.click(screen.getByRole('button', { name: 'Import' }));

    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith('import_machine_profile', {
        path: '/tmp/device-shared.bbprofile',
      });
      expect((screen.getByLabelText('Name') as HTMLInputElement).value).toBe(
        'Device Shared Profile',
      );
    });
    expect(loadProfiles).toHaveBeenCalledTimes(2);
    expect(setActiveProfile).not.toHaveBeenCalled();
  });

  it('Profiles tab exports only the saved selection and disables export when dirty', async () => {
    const profile = makeProfile({ id: 'device-saved-1', name: 'Device/Saved' });
    useMachineStore.setState({
      profiles: [profile],
      activeProfileId: null,
      loadProfiles: vi.fn().mockResolvedValue(undefined),
      saveProfile: vi.fn().mockResolvedValue(undefined),
      deleteProfile: vi.fn().mockResolvedValue(undefined),
      setActiveProfile: vi.fn().mockResolvedValue(undefined),
    });
    mockSave.mockResolvedValue('/tmp/device-export');
    mockInvoke.mockResolvedValue(undefined);

    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('tab-profiles'));
    fireEvent.click(screen.getByText('Device/Saved'));

    const exportButton = screen.getByRole('button', { name: 'Export' }) as HTMLButtonElement;
    expect(exportButton.disabled).toBe(false);
    fireEvent.click(exportButton);

    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith('export_machine_profile', {
        profileId: 'device-saved-1',
        path: '/tmp/device-export.bbprofile',
      });
    });

    fireEvent.change(screen.getByLabelText('Name'), { target: { value: 'Device Unsaved' } });
    expect(exportButton.disabled).toBe(true);
    expect(mockSave).toHaveBeenCalledTimes(1);
  });

  it('Profiles tab holds dirty imports behind discard confirmation', async () => {
    const profile = makeProfile({ id: 'device-saved-2', name: 'Device Current' });
    const importedProfile = makeProfile({ id: 'device-imported-2', name: 'Device Imported' });
    const loadProfiles = vi.fn().mockResolvedValue(undefined);
    const setActiveProfile = vi.fn().mockResolvedValue(undefined);
    useMachineStore.setState({
      profiles: [profile],
      activeProfileId: null,
      loadProfiles,
      saveProfile: vi.fn().mockResolvedValue(undefined),
      deleteProfile: vi.fn().mockResolvedValue(undefined),
      setActiveProfile,
    });
    mockOpen.mockResolvedValue('/tmp/device-replacement.bbprofile');
    mockInvoke.mockImplementation((command: string) =>
      command === 'import_machine_profile'
        ? Promise.resolve(importedProfile)
        : Promise.resolve(null),
    );

    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('tab-profiles'));
    fireEvent.click(screen.getByText('Device Current'));
    fireEvent.change(screen.getByLabelText('Name'), { target: { value: 'Device Unsaved' } });
    fireEvent.click(screen.getByRole('button', { name: 'Import' }));

    await waitFor(() => {
      expect(screen.getByText('Discard unsaved machine profile changes?')).toBeDefined();
    });
    expect(mockInvoke.mock.calls.some(([command]) => command === 'import_machine_profile')).toBe(
      false,
    );
    expect((screen.getByLabelText('Name') as HTMLInputElement).value).toBe('Device Unsaved');

    fireEvent.click(screen.getByRole('button', { name: 'Discard' }));

    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith('import_machine_profile', {
        path: '/tmp/device-replacement.bbprofile',
      });
      expect((screen.getByLabelText('Name') as HTMLInputElement).value).toBe('Device Imported');
    });
    expect(setActiveProfile).not.toHaveBeenCalled();
  });

  it('Profiles tab exposes output policy and calibration controls for non-active profiles', async () => {
    const testProfile = makeProfile({
      id: 'prof-2',
      name: 'Saved Profile',
      use_constant_power: true,
      emit_s_every_g1: true,
      use_g0_for_overscan: true,
      enable_dot_width: true,
      dot_width_mm: 0.12,
      enable_scanning_offset: true,
      scanning_offsets: [{ speed_mm_min: 1200, offset_mm: 0.08 }],
    });

    useMachineStore.setState({
      profiles: [testProfile],
      activeProfileId: null,
      loadProfiles: vi.fn().mockResolvedValue(undefined),
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('tab-profiles'));
    fireEvent.click(screen.getByText('Saved Profile'));

    await waitFor(() => {
      expect(screen.getByText('Output policy')).toBeDefined();
    });

    expect(screen.getByText('Constant Power (M3)')).toBeDefined();
    expect(screen.getByText('Emit S on Every G1')).toBeDefined();
    expect(screen.getByText('S-value Max')).toBeDefined();
    expect(screen.getByText('Use G0 for Overscan')).toBeDefined();
    expect(screen.getByText('Origin')).toBeDefined();
    expect(screen.getByText('Camera metadata')).toBeDefined();
    expect(screen.getAllByText('Calibration').length).toBeGreaterThan(0);
    expect(screen.getByRole('checkbox', { name: 'Enable Dot Width Correction' })).toBeDefined();
    expect(screen.getByText('Enable Scanning Offset')).toBeDefined();
    expect(screen.getByTestId('scanning-offset-table')).toBeDefined();
  });

  it('Profiles tab edits and saves multiline start and end G-code', async () => {
    const saveProfile = vi.fn().mockResolvedValue(undefined);
    const testProfile = makeProfile({
      id: 'prof-gcode',
      name: 'G-code Profile',
      job_header_gcode: 'T10M6\nG54',
      job_footer_gcode: 'M5\nM30',
    });

    useMachineStore.setState({
      profiles: [testProfile],
      activeProfileId: null,
      loadProfiles: vi.fn().mockResolvedValue(undefined),
      saveProfile,
      deleteProfile: vi.fn().mockResolvedValue(undefined),
      setActiveProfile: vi.fn().mockResolvedValue(undefined),
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('tab-profiles'));
    fireEvent.click(screen.getByText('G-code Profile'));

    const startGcode = (await screen.findByLabelText('Start G-code')) as HTMLTextAreaElement;
    const endGcode = screen.getByLabelText('End G-code') as HTMLTextAreaElement;

    expect(startGcode.tagName).toBe('TEXTAREA');
    expect(startGcode.value).toBe('T10M6\nG54');
    expect(endGcode.tagName).toBe('TEXTAREA');
    expect(endGcode.value).toBe('M5\nM30');
    const help = screen.getByText(
      /End G-code runs after planned motion and Z return, but before Beam Bench's final M5/,
    );
    expect(startGcode.getAttribute('aria-describedby')).toBe(help.id);
    expect(endGcode.getAttribute('aria-describedby')).toBe(help.id);

    fireEvent.change(startGcode, { target: { value: 'T10M6\nG55\nG90' } });
    fireEvent.change(endGcode, { target: { value: 'M5\nG0 X0 Y0' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));

    await waitFor(() => {
      expect(saveProfile).toHaveBeenCalledWith(
        expect.objectContaining({
          job_header_gcode: 'T10M6\nG55\nG90',
          job_footer_gcode: 'M5\nG0 X0 Y0',
        }),
      );
    });
  });

  it('preserves per-profile drafts when switching the active profile from Connection', async () => {
    const profiles = [
      makeProfile({ id: 'prof-1', name: 'Profile One' }),
      makeProfile({ id: 'prof-2', name: 'Profile Two', bed_width_mm: 500, bed_height_mm: 320 }),
    ];

    const setActiveProfile = vi.fn(async (id: string | null) => {
      useMachineStore.setState({ activeProfileId: id });
    });

    useMachineStore.setState({
      profiles,
      activeProfileId: 'prof-1',
      setActiveProfile,
      refreshPorts: vi.fn().mockResolvedValue(undefined),
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('tab-machine'));

    await waitFor(() => {
      expect(screen.getByLabelText('Bed Width (mm)')).toBeDefined();
    });

    fireEvent.change(screen.getByLabelText('Bed Width (mm)'), { target: { value: '450' } });

    fireEvent.click(screen.getByTestId('tab-connection'));
    await chooseOptionByValue('Profile', 'prof-2');

    await waitFor(() => {
      expect(setActiveProfile).toHaveBeenCalledWith('prof-2');
    });

    fireEvent.click(screen.getByTestId('tab-machine'));

    await waitFor(() => {
      expect((screen.getByLabelText('Bed Width (mm)') as HTMLInputElement).value).toBe('500');
    });

    fireEvent.click(screen.getByTestId('tab-connection'));
    await chooseOptionByValue('Profile', 'prof-1');
    fireEvent.click(screen.getByTestId('tab-machine'));

    await waitFor(() => {
      expect((screen.getByLabelText('Bed Width (mm)') as HTMLInputElement).value).toBe('450');
    });
  });

  it('guards tab changes and closing when Profiles has an unsaved draft', async () => {
    const profile = makeProfile({ name: 'Draft Guard' });
    const saveProfile = vi.fn().mockResolvedValue(undefined);
    const onClose = vi.fn();
    useMachineStore.setState({
      profiles: [profile], activeProfileId: null, saveProfile, loadProfiles: vi.fn().mockResolvedValue(undefined),
    });
    render(<DeviceSettingsDialog initialTab="profiles" onClose={onClose} />);
    fireEvent.click(screen.getByText(profile.name));
    fireEvent.change(screen.getByLabelText('Name'), { target: { value: 'New name' } });
    fireEvent.click(screen.getByTestId('tab-connection'));
    fireEvent.click(screen.getByRole('button', { name: 'Keep Editing' }));
    expect((screen.getByLabelText('Name') as HTMLInputElement).value).toBe('New name');
    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    expect(onClose).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole('button', { name: 'Save & Close' }));
    await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
    expect(saveProfile).toHaveBeenCalledWith(expect.objectContaining({ name: 'New name' }));
  });

  it('guards switching profiles in the Profiles tab when edits are dirty', async () => {
    const profiles = [
      makeProfile({ id: 'prof-1', name: 'Profile One' }),
      makeProfile({ id: 'prof-2', name: 'Profile Two', bed_width_mm: 500, bed_height_mm: 320 }),
    ];

    useMachineStore.setState({
      profiles,
      activeProfileId: null,
      loadProfiles: vi.fn().mockResolvedValue(undefined),
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('tab-profiles'));
    fireEvent.click(screen.getByText('Profile One'));

    await waitFor(() => {
      expect((screen.getByLabelText('Name') as HTMLInputElement).value).toBe('Profile One');
    });

    fireEvent.change(screen.getByLabelText('Name'), { target: { value: 'Dirty Name' } });
    fireEvent.click(screen.getByText('Profile Two'));

    expect(screen.getByText('Discard unsaved machine profile changes?')).toBeDefined();
    expect((screen.getByLabelText('Name') as HTMLInputElement).value).toBe('Dirty Name');

    fireEvent.click(screen.getByRole('button', { name: 'Keep Editing' }));
    expect(screen.queryByText('Discard unsaved machine profile changes?')).toBeNull();
    expect((screen.getByLabelText('Name') as HTMLInputElement).value).toBe('Dirty Name');

    fireEvent.click(screen.getByText('Profile Two'));
    fireEvent.click(screen.getByRole('button', { name: 'Discard' }));
    await waitFor(() => {
      expect((screen.getByLabelText('Name') as HTMLInputElement).value).toBe('Profile Two');
    });
  });

  it('Profiles tab preserves dirty edits when profile list refreshes', async () => {
    const staleProfile = makeProfile({
      id: 'prof-3',
      name: 'Needs Normalize',
      enable_scanning_offset: true,
      scanning_offsets: [
        { speed_mm_min: 3000, offset_mm: 0.3 },
        { speed_mm_min: 1000, offset_mm: 0.1 },
      ],
    });

    useMachineStore.setState({
      profiles: [staleProfile],
      activeProfileId: null,
      loadProfiles: vi.fn().mockResolvedValue(undefined),
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('tab-profiles'));
    fireEvent.click(screen.getByText('Needs Normalize'));

    await waitFor(() => {
      expect(screen.getByTestId('scanning-offset-table')).toBeDefined();
    });

    fireEvent.change(screen.getByLabelText('Name'), { target: { value: 'Unsaved Name' } });

    await act(async () => {
      useMachineStore.setState({
        profiles: [
          {
            ...staleProfile,
            scanning_offsets: [
              { speed_mm_min: 1000, offset_mm: 0.1 },
              { speed_mm_min: 3000, offset_mm: 0.3 },
            ],
          },
        ],
      });
    });

    expect((screen.getByLabelText('Name') as HTMLInputElement).value).toBe('Unsaved Name');
    const inputs = within(screen.getByTestId('scanning-offset-table')).getAllByRole('spinbutton');
    expect((inputs[0] as HTMLInputElement).value).toBe('3000');
  });

  it('Profiles tab defaults new profiles to bottom-left origin', async () => {
    useMachineStore.setState({
      profiles: [],
      activeProfileId: null,
      loadProfiles: vi.fn().mockResolvedValue(undefined),
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('tab-profiles'));
    fireEvent.click(screen.getByText('New'));

    await waitFor(() => {
      expect(selectedOptionValue('Origin')).toBe('bottom_left');
    });
    expect((screen.getByRole('button', { name: 'Export' }) as HTMLButtonElement).disabled).toBe(
      true,
    );
  });

  it('Profiles tab saves a new profile before activating it and keeps delete disabled', async () => {
    const callOrder: string[] = [];
    const saveProfile = vi.fn(async (_profile: MachineProfile) => {
      callOrder.push('save');
    });
    const setActiveProfile = vi.fn(async (_profileId: string | null) => {
      callOrder.push('activate');
    });
    const deleteProfile = vi.fn().mockResolvedValue(undefined);
    useMachineStore.setState({
      profiles: [],
      activeProfileId: null,
      loadProfiles: vi.fn().mockResolvedValue(undefined),
      saveProfile,
      deleteProfile,
      setActiveProfile,
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('tab-profiles'));
    fireEvent.click(screen.getByText('New'));

    const deleteButton = await screen.findByRole('button', { name: 'Delete' });
    expect((deleteButton as HTMLButtonElement).disabled).toBe(true);

    fireEvent.click(screen.getByRole('button', { name: 'Set Active' }));

    await waitFor(() => {
      expect(saveProfile).toHaveBeenCalledTimes(1);
      expect(setActiveProfile).toHaveBeenCalledTimes(1);
    });
    const savedProfile = saveProfile.mock.calls[0][0];
    expect(setActiveProfile).toHaveBeenCalledWith(savedProfile.id);
    expect(callOrder).toEqual(['save', 'activate']);
    expect(deleteProfile).not.toHaveBeenCalled();
  });

  it('Profiles tab does not activate a new profile when saving fails', async () => {
    const saveProfile = vi.fn().mockRejectedValue(new Error('save failed'));
    const setActiveProfile = vi.fn().mockResolvedValue(undefined);
    useMachineStore.setState({
      profiles: [],
      activeProfileId: null,
      loadProfiles: vi.fn().mockResolvedValue(undefined),
      saveProfile,
      deleteProfile: vi.fn().mockResolvedValue(undefined),
      setActiveProfile,
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('tab-profiles'));
    fireEvent.click(screen.getByText('New'));
    fireEvent.click(await screen.findByRole('button', { name: 'Set Active' }));

    await waitFor(() => {
      expect(saveProfile).toHaveBeenCalledTimes(1);
    });
    expect(setActiveProfile).not.toHaveBeenCalled();
    expect(screen.getByLabelText('Name')).toBeDefined();
  });

  it('scanning offset table add/remove entries', async () => {
    const testProfile = makeProfile({
      enable_scanning_offset: true,
      scanning_offsets: [] as { speed_mm_min: number; offset_mm: number }[],
    });

    useMachineStore.setState({
      profiles: [testProfile],
      activeProfileId: 'prof-1',
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('tab-machine'));

    await waitFor(() => {
      expect(screen.getByTestId('scanning-offset-table')).toBeDefined();
    });

    // Add an entry
    fireEvent.click(screen.getByText('Add Entry'));

    await waitFor(() => {
      // Should now have a remove button for the new entry
      expect(screen.getByRole('button', { name: 'Remove entry' })).toBeDefined();
    });

    // Remove it
    fireEvent.click(screen.getByRole('button', { name: 'Remove entry' }));

    await waitFor(() => {
      expect(screen.queryByRole('button', { name: 'Remove entry' })).toBeNull();
    });
  });

  it('Machine tab save passes output-policy and calibration fields', async () => {
    const testProfile = makeProfile({
      use_constant_power: true,
      emit_s_every_g1: true,
      use_g0_for_overscan: false,
      enable_dot_width: false,
      dot_width_mm: 0,
      enable_scanning_offset: false,
      scanning_offsets: [],
    });

    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'save_machine_profile') {
        return Promise.resolve(testProfile);
      }
      return Promise.resolve(null);
    });

    useMachineStore.setState({
      profiles: [testProfile],
      activeProfileId: 'prof-1',
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('tab-machine'));

    await waitFor(() => {
      expect(screen.getByTestId('machine-save-btn')).toBeDefined();
    });

    fireEvent.click(screen.getByTestId('machine-save-btn'));

    await waitFor(() => {
      const saveCalls = mockInvoke.mock.calls.filter(
        (call: unknown[]) => call[0] === 'save_machine_profile',
      );
      expect(saveCalls.length).toBeGreaterThanOrEqual(1);
      const savedArgs = saveCalls[0][1] as { profile: Record<string, unknown> };
      expect(savedArgs.profile.use_constant_power).toBe(true);
      expect(savedArgs.profile.emit_s_every_g1).toBe(true);
    });
  });

  it('Machine tab preserves dirty edits when the active profile refreshes', async () => {
    const profile = makeProfile({ id: 'prof-4', name: 'Active Profile' });

    useMachineStore.setState({
      profiles: [profile],
      activeProfileId: 'prof-4',
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('tab-machine'));

    await waitFor(() => {
      expect((screen.getByLabelText('Bed Width (mm)') as HTMLInputElement).value).toBe('400');
    });

    fireEvent.change(screen.getByLabelText('Bed Width (mm)'), { target: { value: '450' } });

    await act(async () => {
      useMachineStore.setState({
        profiles: [{ ...profile, bed_width_mm: 420 }],
        activeProfileId: 'prof-4',
      });
    });

    expect((screen.getByLabelText('Bed Width (mm)') as HTMLInputElement).value).toBe('450');
  });

  it('Profiles tab keeps the editor open when delete fails', async () => {
    const deleteProfile = vi.fn().mockRejectedValue(new Error('delete failed'));
    const profile = makeProfile({ id: 'prof-5', name: 'Delete Fail' });

    useMachineStore.setState({
      profiles: [profile],
      activeProfileId: null,
      deleteProfile,
      loadProfiles: vi.fn().mockResolvedValue(undefined),
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('tab-profiles'));
    fireEvent.click(screen.getByText('Delete Fail'));

    await waitFor(() => {
      expect((screen.getByLabelText('Name') as HTMLInputElement).value).toBe('Delete Fail');
    });

    fireEvent.click(screen.getByText('Delete'));

    await waitFor(() => {
      expect(deleteProfile).toHaveBeenCalledWith('prof-5');
    });
    expect((screen.getByLabelText('Name') as HTMLInputElement).value).toBe('Delete Fail');
  });

  it('GRBL tab shows backend errors instead of a fake empty state', async () => {
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'get_grbl_settings') {
        return Promise.reject(new Error('No active machine session'));
      }
      return Promise.resolve(null);
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('tab-grbl'));

    await waitFor(() => {
      expect(screen.getByTestId('grbl-error').textContent).toContain('No active machine session');
    });
    expect(screen.queryByText('No GRBL settings available')).toBeNull();
  });

  it('applies live GRBL power and speed values to the active profile', async () => {
    const profile = makeProfile({
      id: 'prof-apply',
      name: 'Active Profile',
      s_value_max: 1000,
      max_speed_mm_min: 3000,
    });
    const saveProfile = vi.fn().mockResolvedValue(undefined);
    const push = vi.fn();
    useMachineStore.setState({
      profiles: [profile],
      activeProfileId: 'prof-apply',
      saveProfile,
    });
    useNotificationStore.setState({ push });
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'get_grbl_settings') {
        return Promise.resolve({ $30: '255', $110: '8000', $111: '6000' });
      }
      return Promise.resolve(null);
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('tab-grbl'));

    await screen.findByText('$30');
    fireEvent.click(screen.getByText('Apply to Active Profile'));

    await waitFor(() => {
      expect(saveProfile).toHaveBeenCalledWith(
        expect.objectContaining({
          id: 'prof-apply',
          s_value_max: 255,
          max_speed_mm_min: 6000,
        }),
      );
    });
    expect(push).toHaveBeenCalledWith('Applied GRBL settings to active profile', 'success');
  });

  it('Controller tab shows backend errors instead of a fake empty state', async () => {
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'get_controller_info') {
        return Promise.reject(new Error('Only GRBL sessions support controller info query'));
      }
      return Promise.resolve(null);
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('tab-controller'));

    await waitFor(() => {
      expect(screen.getByTestId('controller-error').textContent).toContain(
        'Only GRBL sessions support controller info query',
      );
    });
    expect(screen.queryByText('No controller info available')).toBeNull();
  });

  it.each(['grbl', 'fluid_nc', 'grbl_hal', 'marlin', 'snapmaker', 'smoothieware'])(
    'offers the confirmed %s draft driver without connecting', (driver) => {
      const profile = makeProfile({ firmware_type: driver, default_baud_rate: 250000, connection_preference: null });
      const connect = vi.fn();
      useMachineStore.setState({
        profiles: [profile], activeProfileId: profile.id, sessionState: 'disconnected',
        availablePorts: [{ port_name: 'COM3', description: '', manufacturer: '', vid: null, pid: null }],
        controllerSelection: { mode: 'auto_detect' }, connect, refreshPorts: vi.fn(),
      });
      render(<DeviceSettingsDialog onClose={vi.fn()} />);
      expect(selectedOptionValue('Connection')).toBe('serial');
      expect(selectedOptionValue('Controller')).toBe(driver);
      expect(selectedOptionValue('Baud Rate')).toBe('250000');
      expect(connect).not.toHaveBeenCalled();
    },
  );

  it('does not select an unknown firmware string as a serial driver', () => {
    const profile = makeProfile({ firmware_type: 'unrecognized' });
    useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id, refreshPorts: vi.fn() });
    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    expect(useMachineStore.getState().controllerSelection).toEqual({ mode: 'known_driver', driver: 'grbl' });
  });

  it('only reconnects a saved serial port while it is present in discovery', () => {
    const connect = vi.fn();
    const disconnect = vi.fn();
    const port = (port_name: string) => ({
      port_name, description: '', manufacturer: '', vid: null, pid: null,
    });
    const profile = makeProfile({
      firmware_type: 'marlin',
      connection_preference: {
        type: 'serial', port_name: 'COM3', baud_rate: 115200,
        controller_selection: { mode: 'known_driver', driver: 'grbl' },
      },
    });
    useMachineStore.setState({
      sessionState: 'disconnected',
      connectedPort: null,
      availablePorts: [port('COM1')],
      profiles: [profile],
      activeProfileId: profile.id,
      loading: false,
      controllerConnectionChallenge: null,
      connect,
      disconnect,
      refreshPorts: vi.fn().mockResolvedValue(undefined),
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    const connectButton = screen.getByRole('button', { name: 'Connect' }) as HTMLButtonElement;
    expect(selectedOptionValue('Controller')).toBe('grbl');
    expect(connectButton.disabled).toBe(true);
    fireEvent.click(connectButton);
    expect(connect).not.toHaveBeenCalled();

    act(() => useMachineStore.setState({ availablePorts: [port('COM1'), port('COM3')] }));
    expect(selectedOptionValue('Port')).toBe('COM3');
    expect(connectButton.disabled).toBe(false);
    fireEvent.click(connectButton);
    expect(connect).toHaveBeenCalledExactlyOnceWith('COM3', 115200);

    act(() => useMachineStore.setState({ availablePorts: [port('COM1')] }));
    expect(connectButton.disabled).toBe(true);
    fireEvent.click(connectButton);
    expect(connect).toHaveBeenCalledTimes(1);

    act(() => useMachineStore.setState({ sessionState: 'ready', connectedPort: 'COM3' }));
    const disconnectButton = screen.getByRole('button', { name: 'Disconnect' }) as HTMLButtonElement;
    expect(disconnectButton.disabled).toBe(false);
    fireEvent.click(disconnectButton);
    expect(disconnect).toHaveBeenCalledOnce();
  });

  it.each(atomstackPresetCases.filter((preset) => preset.baud === 460800))(
    'restores $presetId and connects at its documented USB rate',
    async ({ presetId, name, baud, width, height }) => {
      const connect = vi.fn();
      const profile = makeProfile({
        name,
        preset_id: presetId,
        preset_version: 1,
        firmware_type: 'grbl',
        default_baud_rate: baud,
        bed_width_mm: width,
        bed_height_mm: height,
        connection_preference: {
          type: 'serial', port_name: 'COM3', baud_rate: baud,
          controller_selection: { mode: 'known_driver', driver: 'grbl' },
        },
      });
      useMachineStore.setState({
        profiles: [profile], activeProfileId: profile.id,
        sessionState: 'disconnected', connectedPort: null,
        availablePorts: [{ port_name: 'COM3', description: '', manufacturer: '', vid: null, pid: null }],
        controllerConnectionChallenge: null, loading: false,
        connect, refreshPorts: vi.fn().mockResolvedValue(undefined),
      });
      const first = render(<DeviceSettingsDialog onClose={vi.fn()} />);
      await waitFor(() => expect(selectedOptionValue('Baud Rate')).toBe('460800'));
      first.unmount();
      render(<DeviceSettingsDialog onClose={vi.fn()} />);
      await waitFor(() => expect(selectedOptionValue('Port')).toBe('COM3'));
      expect(selectedOptionValue('Baud Rate')).toBe('460800');
      fireEvent.click(screen.getByRole('button', { name: 'Connect' }));
      expect(connect).toHaveBeenCalledExactlyOnceWith('COM3', 460800);
    },
  );

  it('allows retrying connection from transient states', async () => {
    const connect = vi.fn();

    useMachineStore.setState({
      sessionState: 'connecting',
      // full PortInfo shape matches backend serialization.
      availablePorts: [
        { port_name: '/dev/ttyUSB0', description: '', manufacturer: '', vid: null, pid: null },
      ],
      profiles: [],
      activeProfileId: null,
      loading: false,
      connect,
      disconnect: vi.fn(),
      refreshPorts: vi.fn(),
      setActiveProfile: vi.fn(),
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);

    await chooseOptionByValue('Port', '/dev/ttyUSB0');
    fireEvent.click(screen.getByText('Connect'));

    await waitFor(() => {
      expect(connect).toHaveBeenCalledWith('/dev/ttyUSB0', 115200);
    });
  });

  it('restores Direct USB after applying a Nano preset in the open Profiles tab', async () => {
    const profile = makeProfile({ name: 'My K40' });
    const preset = { id: 'k40_lihuiyu_m2_nano', name: 'K40 CO2 40W (Lihuiyu M2 Nano)', description: 'Nano' };
    let saved = profile;
    const connectUsb = vi.fn();
    useMachineStore.setState({
      profiles: [profile], activeProfileId: profile.id, sessionState: 'disconnected', connectUsb,
      refreshPorts: vi.fn().mockResolvedValue(undefined),
      refreshLihuiyuUsbDevices: vi.fn().mockResolvedValue(undefined),
      loadProfiles: async () => useMachineStore.setState({ profiles: [saved] }),
    });
    mockInvoke.mockImplementation(async command => {
      if (command === 'get_machine_profile_presets') return [preset];
      if (command === 'apply_machine_profile_preset') {
        saved = { ...profile, preset_id: preset.id, firmware_type: ' Lihuiyu ' };
        return { profile: saved, diff: [] };
      }
      return [];
    });
    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    expect(selectedOptionValue('Connection')).toBe('serial');
    fireEvent.click(screen.getByTestId('tab-profiles'));
    fireEvent.click(screen.getByRole('button', { name: /My K40/ }));
    await waitFor(() => expect(screen.getByTestId('machine-preset-select').textContent).toContain('Nano'));
    fireEvent.click(screen.getByTestId('machine-preset-preview'));
    const apply = screen.getByTestId('machine-preset-apply') as HTMLButtonElement;
    await waitFor(() => expect(apply.disabled).toBe(false));
    fireEvent.click(apply);
    await waitFor(() => expect(useMachineStore.getState().profiles[0].preset_id).toBe(preset.id));
    fireEvent.click(screen.getByTestId('tab-connection'));
    expect(selectedOptionValue('Connection')).toBe('usb_packet');
    expect(selectedOptionValue('Controller')).toBe('lihuiyu');
    expect(connectUsb).not.toHaveBeenCalled();
    act(() => useMachineStore.setState({ profiles: [profile] }));
    expect(selectedOptionValue('Connection')).toBe('serial');
    expect(selectedOptionValue('Controller')).toBe('grbl');
  });

  it('defers a new preset on the same profile until disconnect', async () => {
    const profile = makeProfile({ preset_id: 'k40_co2_40w_vms_tech_lx2b', default_baud_rate: 921600 });
    useMachineStore.setState({
      profiles: [profile], activeProfileId: profile.id, sessionState: 'disconnected',
      refreshPorts: vi.fn().mockResolvedValue(undefined),
    });
    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    expect(selectedOptionValue('Baud Rate')).toBe('921600');
    act(() => useMachineStore.setState({
      sessionState: 'ready', profiles: [{ ...profile, preset_id: 'monport_k40_pro', default_baud_rate: 115200 }],
    }));
    expect(selectedOptionLabel('Baud Rate')).toBe('921600');
    act(() => useMachineStore.setState({ sessionState: 'disconnected' }));
    expect(selectedOptionValue('Baud Rate')).toBe('115200');
  });

  it.each(['laserpecker_lx1', 'laserpecker_lx1_max'])('opens %s on the named serial adapter', (preset_id) => {
    const profile = makeProfile({ preset_id, default_baud_rate: 460800 });
    const connect = vi.fn();
    useMachineStore.setState({
      profiles: [profile], activeProfileId: profile.id, sessionState: 'disconnected',
      refreshPorts: vi.fn().mockResolvedValue(undefined), connect,
    });
    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    expect(selectedOptionValue('Connection')).toBe('serial');
    expect(selectedOptionValue('Controller')).toBe('laser_pecker');
    expect(selectedOptionValue('Baud Rate')).toBe('460800');
    expect(connect).not.toHaveBeenCalled();
  });

  it('opens LX2 on the existing LaserPecker TCP endpoint without connecting', () => {
    const profile = makeProfile({ preset_id: 'laserpecker_lx2' });
    const connectNetwork = vi.fn();
    useMachineStore.setState({
      profiles: [profile], activeProfileId: profile.id, sessionState: 'disconnected',
      refreshPorts: vi.fn().mockResolvedValue(undefined), connectNetwork,
    });
    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    expect(selectedOptionValue('Connection')).toBe('tcp');
    expect(selectedOptionValue('Controller')).toBe('laser_pecker');
    expect((screen.getByLabelText('Host') as HTMLInputElement).value).toBe('192.168.253.1');
    expect((screen.getByLabelText('TCP port') as HTMLInputElement).value).toBe('8888');
    expect(connectNetwork).not.toHaveBeenCalled();
  });

  it('preserves explicitly saved LX transports, endpoints and drivers', () => {
    const serial = makeProfile({
      preset_id: 'laserpecker_lx2',
      connection_preference: {
        type: 'serial', port_name: 'COM3', baud_rate: 250000,
        controller_selection: { mode: 'known_driver', driver: 'grbl' },
      },
    });
    const network = makeProfile({
      id: 'prof-2', preset_id: 'laserpecker_lx1',
      connection_preference: {
        type: 'network', host: 'lx.local', port: 9000,
        controller_selection: { mode: 'known_driver', driver: 'fluid_nc' },
      },
    });
    useMachineStore.setState({
      profiles: [serial, network], activeProfileId: serial.id, sessionState: 'disconnected',
      availablePorts: [{ port_name: 'COM3', vid: null, pid: null, manufacturer: '', description: '' }],
      refreshPorts: vi.fn().mockResolvedValue(undefined),
    });
    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    expect(selectedOptionValue('Connection')).toBe('serial');
    expect(selectedOptionValue('Controller')).toBe('grbl');
    expect(selectedOptionValue('Port')).toBe('COM3');
    expect(selectedOptionValue('Baud Rate')).toBe('250000');
    act(() => useMachineStore.setState({ activeProfileId: network.id }));
    expect(selectedOptionValue('Connection')).toBe('tcp');
    expect(selectedOptionValue('Controller')).toBe('fluid_nc');
    expect((screen.getByLabelText('Host') as HTMLInputElement).value).toBe('lx.local');
    expect((screen.getByLabelText('TCP port') as HTMLInputElement).value).toBe('9000');
  });

  const serialPresets = [
    ['snapmaker_2_a250_40w', 'snapmaker', 'snapmaker', 115200],
    ['k40_omtech_plus_smoothie', 'smoothieware', 'smoothieware', 115200],
    ['laserpecker_lp2_plus_slide', 'laser_pecker', 'laser_pecker', 460800],
    ['laserpecker_lp4_450nm', 'grbl', 'laser_pecker', 460800],
  ] as const;

  it.each(serialPresets)('keeps the saved USB port and selects the adapter for %s', async (id, firmware, driver, baud) => {
    const profile = makeProfile({
      firmware_type: firmware, preset_id: id, default_baud_rate: baud,
      connection_preference: {
        type: 'serial', port_name: 'COM3', baud_rate: 250000,
        controller_selection: { mode: 'known_driver', driver: 'grbl' },
      },
    });
    const connect = vi.fn();
    useMachineStore.setState({
      profiles: [profile], activeProfileId: profile.id, sessionState: 'disconnected',
      availablePorts: [{ port_name: 'COM3', vid: null, pid: null, manufacturer: '', description: '' }],
      refreshPorts: vi.fn().mockResolvedValue(undefined), connect,
    });
    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    expect(selectedOptionValue('Connection')).toBe('serial');
    expect(selectedOptionValue('Controller')).toBe(driver);
    expect(selectedOptionValue('Port')).toBe('COM3');
    expect(selectedOptionValue('Baud Rate')).toBe(String(baud));
    expect(connect).not.toHaveBeenCalled();
  });

  it.each(serialPresets)('restores a custom baud rate saved for the adapter of %s', (id, firmware, driver, baud) => {
    const profile = makeProfile({
      firmware_type: firmware, preset_id: id, default_baud_rate: baud,
      connection_preference: {
        type: 'serial', port_name: 'COM3', baud_rate: 250000,
        controller_selection: { mode: 'known_driver', driver },
      },
    });
    useMachineStore.setState({
      profiles: [profile], activeProfileId: profile.id, sessionState: 'disconnected',
      refreshPorts: vi.fn().mockResolvedValue(undefined),
    });
    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    expect(selectedOptionValue('Controller')).toBe(driver);
    expect(selectedOptionValue('Baud Rate')).toBe('250000');
  });

  it.each(['m2', 'm3'])('opens Direct USB for a K40 %s Nano over a previous serial choice', async (board) => {
    const profile = makeProfile({
      firmware_type: 'lihuiyu', preset_id: `k40_lihuiyu_${board}_nano`,
      connection_preference: {
        type: 'serial', port_name: 'COM3', baud_rate: 9600,
        controller_selection: { mode: 'known_driver', driver: 'grbl' },
      },
    });
    const connectUsb = vi.fn();
    const refreshLihuiyuUsbDevices = vi.fn().mockResolvedValue(undefined);
    useMachineStore.setState({
      profiles: [profile], activeProfileId: profile.id, sessionState: 'disconnected',
      connectedPort: null, availablePorts: [], loading: false, availableLihuiyuUsbDevices: [],
      controllerConnectionChallenge: null, controllerSelection: { mode: 'known_driver', driver: 'grbl' },
      refreshPorts: vi.fn().mockResolvedValue(undefined), refreshLihuiyuUsbDevices, connectUsb,
    });
    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    await waitFor(() => {
      expect(selectedOptionValue('Connection')).toBe('usb_packet');
      expect(selectedOptionValue('Controller')).toBe('lihuiyu');
      expect(refreshLihuiyuUsbDevices).toHaveBeenCalled();
    });
    expect(screen.queryByText('GRBL')).toBeNull();
    expect(connectUsb).not.toHaveBeenCalled();
  });

  it.each(['usb', 'wifi'])('selects the native D1 adapter for a new %s preset', async (transport) => {
    const profile = makeProfile({ firmware_type: 'xtool_d1', preset_id: `xtool_d1_pro_20w_${transport}`, default_baud_rate: 230400 });
    useMachineStore.setState({
      profiles: [profile], activeProfileId: profile.id, sessionState: 'disconnected',
      connectedPort: null, availablePorts: [], loading: false,
      controllerConnectionChallenge: null, controllerSelection: { mode: 'known_driver', driver: 'grbl' },
      refreshPorts: vi.fn().mockResolvedValue(undefined),
    });
    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    await waitFor(() => {
      expect(selectedOptionValue('Controller')).toBe('xtool_d1');
      expect(selectedOptionValue('Connection')).toBe(transport === 'usb' ? 'serial' : 'tcp');
    });
    if (transport === 'usb') expect(selectedOptionValue('Baud Rate')).toBe('230400');
  });

  it.each(['xtool_f1_455nm', 'xtool_f1_ultra_1064nm'])(
    'offers the network link of the USB cable for a new %s preset', async (presetId) => {
    const connectNetwork = vi.fn();
    const profile = makeProfile({ firmware_type: 'grbl', preset_id: presetId });
    useMachineStore.setState({
      profiles: [profile], activeProfileId: profile.id, sessionState: 'disconnected',
      connectedPort: null, availablePorts: [], loading: false,
      controllerConnectionChallenge: null, controllerSelection: { mode: 'known_driver', driver: 'grbl' },
      refreshPorts: vi.fn().mockResolvedValue(undefined),
      connectNetwork,
    });
    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    await waitFor(() => {
      expect(selectedOptionValue('Controller')).toBe('grbl');
      expect(selectedOptionValue('Connection')).toBe('tcp');
      expect((screen.getByLabelText('TCP port') as HTMLInputElement).value).toBe('8780');
    });
    // The address survives the clean-up that removes another machine's default.
    expect((screen.getByLabelText('Host') as HTMLInputElement).value).toBe('201.234.3.1');
    fireEvent.click(screen.getByText('Connect'));
    await waitFor(() => {
      expect(connectNetwork).toHaveBeenCalledWith('201.234.3.1', 8780);
    });
  });

  it.each([
    ['longer_ray5_mini', '8847'], ['longer_ray5_minis_5_5w_10w', '8847'], ['longer_ray5_5w', '8080'], ['longer_ray5_10w', '8080'],
    ['longer_ray5_20w', '23'], ['longer_b1_30w', '23'],
  ])('suggests the %s port only after selecting Wi-Fi', async (preset_id, port) => {
    const profile = makeProfile({ firmware_type: 'grbl', preset_id });
    useMachineStore.setState({
      profiles: [profile], activeProfileId: profile.id, sessionState: 'disconnected',
      connectedPort: null, availablePorts: [], loading: false,
      controllerConnectionChallenge: null, controllerSelection: { mode: 'known_driver', driver: 'grbl' },
      refreshPorts: vi.fn().mockResolvedValue(undefined),
    });
    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    await waitFor(() => expect(selectedOptionValue('Connection')).toBe('serial'));
    await chooseOptionByValue('Connection', 'tcp');
    await waitFor(() => {
      expect((screen.getByLabelText('TCP port') as HTMLInputElement).value).toBe(port);
    });
  });

  it.each(['grbl', 'generic_grbl_compatible', 'auto_detect'])(
    'connects a network controller using %s from the Devices connection tab', async (controller) => {
    const connectNetwork = vi.fn();
    useMachineStore.setState({
      sessionState: 'disconnected',
      connectedPort: null,
      availablePorts: [],
      profiles: [],
      activeProfileId: null,
      loading: false,
      controllerConnectionChallenge: null,
      controllerSelection: { mode: 'known_driver', driver: 'grbl' },
      connect: vi.fn(),
      connectNetwork,
      disconnect: vi.fn(),
      refreshPorts: vi.fn().mockResolvedValue(undefined),
      setActiveProfile: vi.fn().mockResolvedValue(undefined),
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);

    await chooseOptionByValue('Connection', 'tcp');
    expect(optionLabels('Connection')).toContain('Network (Wi-Fi / Ethernet)');
    await chooseOptionByValue('Controller', controller);
    expect(selectedOptionValue('Controller')).toBe(controller);
    fireEvent.change(screen.getByLabelText('Host'), { target: { value: 'grblhal.local' } });
    const portInput = screen.getByLabelText('TCP port') as HTMLInputElement;
    fireEvent.change(portInput, { target: { value: '' } });
    expect(portInput.value).toBe('');
    fireEvent.change(screen.getByLabelText('TCP port'), { target: { value: '23' } });
    fireEvent.click(screen.getByText('Connect'));

    expect(connectNetwork).toHaveBeenCalledWith('grblhal.local', 23);
    expect(useMachineStore.getState().controllerSelection).toEqual(
      controller === 'grbl'
        ? { mode: 'known_driver', driver: 'grbl' }
        : { mode: controller },
    );
  });

  it('accepts a pasted host and port without creating a malformed endpoint', async () => {
    const connectNetwork = vi.fn();
    useMachineStore.setState({
      sessionState: 'disconnected',
      connectedPort: null,
      availablePorts: [],
      profiles: [],
      activeProfileId: null,
      loading: false,
      controllerConnectionChallenge: null,
      controllerSelection: { mode: 'known_driver', driver: 'grbl_hal' },
      connect: vi.fn(),
      connectNetwork,
      disconnect: vi.fn(),
      refreshPorts: vi.fn().mockResolvedValue(undefined),
      setActiveProfile: vi.fn().mockResolvedValue(undefined),
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);

    await chooseOptionByValue('Connection', 'tcp');
    fireEvent.change(screen.getByLabelText('Host'), {
      target: { value: '10.0.1.155:8080' },
    });
    fireEvent.click(screen.getByText('Connect'));

    expect(connectNetwork).toHaveBeenCalledWith('10.0.1.155', 8080);
    expect((screen.getByLabelText('Host') as HTMLInputElement).value).toBe('10.0.1.155');
    expect((screen.getByLabelText('TCP port') as HTMLInputElement).value).toBe('8080');
  });

  it.each(['grbl_hal', 'grbl', 'generic_grbl_compatible'])(
    'restores the active profile %s network connection without auto-connecting', async (controller) => {
    const connectNetwork = vi.fn();
    useMachineStore.setState({
      sessionState: 'disconnected',
      connectedPort: null,
      availablePorts: [],
      profiles: [
        makeProfile({
          connection_preference: {
            type: 'network',
            host: '10.0.1.155',
            port: 8080,
            controller_selection: controller === 'generic_grbl_compatible'
              ? { mode: 'generic_grbl_compatible' }
              : { mode: 'known_driver', driver: controller as 'grbl' | 'grbl_hal' },
          },
        }),
      ],
      activeProfileId: 'prof-1',
      loading: false,
      controllerConnectionChallenge: null,
      controllerSelection: { mode: 'known_driver', driver: 'grbl' },
      connect: vi.fn(),
      connectNetwork,
      disconnect: vi.fn(),
      refreshPorts: vi.fn().mockResolvedValue(undefined),
      setActiveProfile: vi.fn().mockResolvedValue(undefined),
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);

    await waitFor(() => {
      expect(selectedOptionValue('Connection')).toBe('tcp');
      expect((screen.getByLabelText('Host') as HTMLInputElement).value).toBe('10.0.1.155');
      expect((screen.getByLabelText('TCP port') as HTMLInputElement).value).toBe('8080');
      expect(selectedOptionValue('Controller')).toBe(controller);
    });
    expect(connectNetwork).not.toHaveBeenCalled();
  });

  it('guides an Ortur owner from the empty direct USB scan to serial and reconnects on the COM port', async () => {
    const port = { port_name: 'COM4', description: 'USB Serial Device', manufacturer: '', vid: null, pid: null };
    const profile = makeProfile({
      name: 'Ortur Laser Master 2 (original)', preset_id: 'ortur_lm2', preset_version: 1,
      firmware_type: 'grbl', bed_width_mm: 400, bed_height_mm: 430, homing_enabled: false,
    });
    const selection = { mode: 'known_driver', driver: 'grbl' } as const;
    useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id });
    mockInvoke.mockImplementation(async (command, args) => {
      if (command === 'list_serial_ports') return [port];
      if (command === 'list_lihuiyu_usb_devices') return [];
      if (command === 'begin_controller_connection') return {
        status: 'connected', session_state: 'ready',
        endpoint: { type: 'serial', port_name: port.port_name, baud_rate: 115200 },
      };
      if (command === 'get_machine_status') return { run_state: 'idle' };
      if (command === 'save_machine_profile') return args.profile;
      return null;
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    expect(optionLabels('Connection')).toEqual(expect.arrayContaining(['Serial (USB / COM port)', 'Direct USB']));
    await chooseOption('Connection', 'Direct USB');
    await waitFor(() => expect(mockInvoke).toHaveBeenCalledWith('list_lihuiyu_usb_devices'));
    expect(optionLabels('USB device')).toContain('No Lihuiyu controllers found');
    expect(screen.getByText('If your GRBL laser plugs in by USB, choose Serial (USB / COM port), then select its port.')).toBeDefined();
    expect((screen.getByRole('button', { name: 'Connect' }) as HTMLButtonElement).disabled).toBe(true);

    await chooseOptionByValue('Connection', 'serial');
    expect(screen.queryByText(/If your GRBL laser plugs in/)).toBeNull();
    await waitFor(() => expect(optionLabels('Port').some((label) => /COM4/.test(label))).toBe(true));
    await chooseOptionByValue('Port', port.port_name);
    await chooseOptionByValue('Controller', 'grbl');

    for (let attempt = 1; attempt <= 2; attempt++) {
      fireEvent.click(screen.getByRole('button', { name: 'Connect' }));
      const disconnect = await screen.findByRole('button', { name: 'Disconnect' });
      expect(useMachineStore.getState().connectedPort).toBe(port.port_name);
      const requests = mockInvoke.mock.calls.filter(([command]) => command === 'begin_controller_connection');
      expect(requests).toHaveLength(attempt);
      expect(requests[attempt - 1]).toEqual(['begin_controller_connection', { portName: port.port_name, baudRate: 115200, selection }]);
      await waitFor(() => expect(useMachineStore.getState().profiles[0].connection_preference).toEqual({
        type: 'serial', port_name: port.port_name, baud_rate: 115200, controller_selection: selection,
      }));
      fireEvent.click(disconnect);
      await screen.findByRole('button', { name: 'Connect' });
    }
    expect(mockInvoke.mock.calls.filter(([command]) => command === 'disconnect_machine')).toHaveLength(2);
    expect(mockInvoke.mock.calls.some(([command]) => command === 'begin_usb_controller_connection')).toBe(false);
  });

  it('blocks an incompatible Lihuiyu Windows driver with actionable guidance', async () => {
    const connectUsb = vi.fn();
    useMachineStore.setState({
      sessionState: 'disconnected',
      connectedPort: null,
      availablePorts: [],
      availableLihuiyuUsbDevices: [
        {
          bus_id: 'PCIROOT(0)#PCI(1400)#USBROOT(0)',
          device_address: 7,
          port_numbers: [1],
          vendor_id: 0x1a86,
          product_id: 0x5512,
          manufacturer: null,
          product: 'CH341 USB',
          serial_number: null,
          has_required_bulk_endpoints: true,
          driver: 'CH341PAR',
          windows_driver_compatible: false,
        },
      ],
      profiles: [],
      activeProfileId: null,
      loading: false,
      controllerConnectionChallenge: null,
      controllerSelection: { mode: 'known_driver', driver: 'grbl' },
      connect: vi.fn(),
      connectNetwork: vi.fn(),
      connectUsb,
      disconnect: vi.fn(),
      refreshPorts: vi.fn().mockResolvedValue(undefined),
      refreshLihuiyuUsbDevices: vi.fn().mockResolvedValue(undefined),
      setActiveProfile: vi.fn().mockResolvedValue(undefined),
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    await chooseOptionByValue('Connection', 'usb_packet');

    const warning = await screen.findByTestId('lihuiyu-windows-driver-warning');
    expect(warning.textContent).toContain('CH341PAR');
    expect(warning.textContent).toContain('requires WinUSB');
    expect(warning.textContent).toContain('software that came with the laser');
    expect(screen.queryByText(/If your GRBL laser plugs in/)).toBeNull();

    const connectButton = screen.getByText('Connect') as HTMLButtonElement;
    expect(connectButton.disabled).toBe(true);
    fireEvent.click(connectButton);
    expect(connectUsb).not.toHaveBeenCalled();
  });

  it('uses the Ruida UDP endpoint defaults without an extra confirmation', async () => {
    const connectNetwork = vi.fn();
    useMachineStore.setState({
      sessionState: 'disconnected',
      connectedPort: null,
      availablePorts: [],
      profiles: [],
      activeProfileId: null,
      loading: false,
      controllerConnectionChallenge: null,
      controllerSelection: { mode: 'known_driver', driver: 'grbl' },
      connect: vi.fn(),
      connectNetwork,
      disconnect: vi.fn(),
      refreshPorts: vi.fn().mockResolvedValue(undefined),
      setActiveProfile: vi.fn().mockResolvedValue(undefined),
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);

    await chooseOptionByValue('Connection', 'tcp');
    await chooseOptionByValue('Controller', 'ruida');
    await waitFor(() => {
      expect((screen.getByLabelText('UDP port') as HTMLInputElement).value).toBe('50200');
    });
    fireEvent.change(screen.getByLabelText('Host'), { target: { value: '192.168.1.100' } });
    fireEvent.click(screen.getByText('Connect'));

    expect(connectNetwork).toHaveBeenCalledWith('192.168.1.100', 50200);
  });

  it('supports Ruida USB serial selection and shows Windows RDWorks VCP guidance when no COM port is found', async () => {
    const connect = vi.fn();
    useMachineStore.setState({
      sessionState: 'disconnected',
      connectedPort: null,
      availablePorts: [],
      profiles: [],
      activeProfileId: null,
      loading: false,
      controllerConnectionChallenge: null,
      controllerSelection: { mode: 'known_driver', driver: 'grbl' },
      connect,
      connectNetwork: vi.fn(),
      disconnect: vi.fn(),
      refreshPorts: vi.fn().mockResolvedValue(undefined),
      setActiveProfile: vi.fn().mockResolvedValue(undefined),
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);

    await chooseOptionByValue('Controller', 'ruida');
    const hint = await screen.findByTestId('ruida-usb-no-port-hint');
    expect(hint.textContent).toContain('RDWorks');
    expect(hint.textContent).toContain('FTDI VCP');
    expect(hint.textContent).toContain('Ethernet');

    act(() => {
      useMachineStore.setState({
        availablePorts: [
          {
            port_name: 'COM4',
            description: 'FTDI USB Serial Port',
            manufacturer: 'FTDI',
            vid: 0x0403,
            pid: 0x6001,
          },
        ],
      });
    });
    await waitFor(() => {
      expect(screen.queryByTestId('ruida-usb-no-port-hint')).toBeNull();
    });
    fireEvent.click(screen.getByText('Connect'));
    expect(connect).toHaveBeenCalledWith('COM4', 115200);
  });

  it('uses the LaserPecker LX2 TCP endpoint defaults without an extra confirmation', async () => {
    const connectNetwork = vi.fn();
    useMachineStore.setState({
      sessionState: 'disconnected',
      connectedPort: null,
      availablePorts: [],
      profiles: [],
      activeProfileId: null,
      loading: false,
      controllerConnectionChallenge: null,
      controllerSelection: { mode: 'known_driver', driver: 'grbl' },
      connect: vi.fn(),
      connectNetwork,
      disconnect: vi.fn(),
      refreshPorts: vi.fn().mockResolvedValue(undefined),
      setActiveProfile: vi.fn().mockResolvedValue(undefined),
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);

    await chooseOptionByValue('Connection', 'tcp');
    await chooseOptionByValue('Controller', 'laser_pecker');
    await waitFor(() => {
      expect((screen.getByLabelText('TCP port') as HTMLInputElement).value).toBe('8888');
    });
    const host = screen.getByLabelText('Host') as HTMLInputElement;
    expect(host.placeholder).toBe('192.168.253.1');
    expect(host.value).toBe('192.168.253.1');
    fireEvent.click(screen.getByText('Connect'));

    expect(connectNetwork).toHaveBeenCalledWith('192.168.253.1', 8888);
  });

  it('uses the original xTool M1 HTTP endpoint defaults without an extra confirmation', async () => {
    const connectNetwork = vi.fn();
    useMachineStore.setState({
      sessionState: 'disconnected',
      connectedPort: null,
      availablePorts: [],
      profiles: [],
      activeProfileId: null,
      loading: false,
      controllerConnectionChallenge: null,
      controllerSelection: { mode: 'known_driver', driver: 'grbl' },
      connect: vi.fn(),
      connectNetwork,
      disconnect: vi.fn(),
      refreshPorts: vi.fn().mockResolvedValue(undefined),
      setActiveProfile: vi.fn().mockResolvedValue(undefined),
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);

    await chooseOptionByValue('Connection', 'tcp');
    await chooseOptionByValue('Controller', 'xtool_m1');
    await waitFor(() => {
      expect((screen.getByLabelText('TCP port') as HTMLInputElement).value).toBe('8080');
    });
    const host = screen.getByLabelText('Host') as HTMLInputElement;
    const expectedHost = xtoolM1DefaultHost();
    expect(host.placeholder).toBe(expectedHost);
    expect(host.value).toBe(expectedHost);
    fireEvent.click(screen.getByText('Connect'));

    expect(connectNetwork).toHaveBeenCalledWith(expectedHost, 8080);
  });

  it.each(['p2', 'p2s', 'x1'])('checks xTool V2 Measure support on %s', async (model) => {
    const profile = makeProfile({ firmware_type: 'xtool_v2', xtool_v2_model: model });
    useMachineStore.setState({
      sessionState: 'ready', runtimeControllerModel: 'xtool_v2',
      profiles: [profile], activeProfileId: profile.id,
      refreshPorts: vi.fn().mockResolvedValue(undefined),
      loadProfiles: vi.fn().mockResolvedValue(undefined),
    });
    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    await screen.findByText('Disconnect');
    expect(Boolean(screen.queryByTestId('device-settings-xtool-v2-measure'))).toBe(model === 'x1');
  });

  it('uses xTool V2 endpoint defaults and offers button pairing when pairing is required', async () => {
    const connectNetwork = vi.fn();
    const pairXToolV2 = vi.fn();
    useMachineStore.setState({
      sessionState: 'disconnected',
      connectedPort: null,
      availablePorts: [],
      profiles: [],
      activeProfileId: null,
      loading: false,
      error: '[xtool_v2_pairing_required] Press button to pair',
      controllerConnectionChallenge: null,
      controllerSelection: { mode: 'known_driver', driver: 'grbl' },
      connect: vi.fn(),
      connectNetwork,
      pairXToolV2,
      disconnect: vi.fn(),
      refreshPorts: vi.fn().mockResolvedValue(undefined),
      setActiveProfile: vi.fn().mockResolvedValue(undefined),
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);

    await chooseOptionByValue('Connection', 'tcp');
    await chooseOptionByValue('Controller', 'xtool_v2');
    await waitFor(() => {
      expect((screen.getByLabelText('TCP port') as HTMLInputElement).value).toBe('28900');
    });
    const host = screen.getByLabelText('Host') as HTMLInputElement;
    expect(host.placeholder).toBe('201.234.3.1');
    expect(host.value).toBe('201.234.3.1');
    fireEvent.click(screen.getByTestId('device-settings-xtool-v2-pair'));

    expect(pairXToolV2).toHaveBeenCalledWith('201.234.3.1', 28900);
  });

  it.each([false, true])('keeps Mac system ports out of the Connect default (saved BLTH %s)', async saved => {
    const connect = vi.fn();
    const port = (port_name: string) => ({
      port_name, description: 'PCI Serial', manufacturer: '', vid: null, pid: null,
    });
    const profile = makeProfile({
      firmware_type: 'grbl',
      connection_preference: saved ? {
        type: 'serial', port_name: '/dev/cu.BLTH', baud_rate: 115200,
        controller_selection: { mode: 'known_driver', driver: 'grbl' },
      } : null,
    });
    const availablePorts = [port('/dev/cu.BLTH'), port('/dev/cu.AudioDevice'), port('/dev/cu.Bluetooth-Incoming-Port')];
    useMachineStore.setState({
      sessionState: 'disconnected', connectedPort: null, availablePorts,
      profiles: [profile], activeProfileId: profile.id, loading: false,
      controllerConnectionChallenge: null, connect, disconnect: vi.fn(),
      refreshPorts: vi.fn().mockResolvedValue(undefined),
    });
    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    const button = screen.getByRole('button', { name: 'Connect' }) as HTMLButtonElement;
    expect(button.disabled).toBe(true);
    fireEvent.click(screen.getByLabelText('Show all ports (2 hidden)'));
    expect(button.disabled).toBe(true);
    expect(optionLabels('Port').join(' ')).toContain('/dev/cu.BLTH');
    act(() => useMachineStore.setState({ availablePorts: [...availablePorts, port('/dev/cu.usbserial-110')] }));
    await waitFor(() => expect(selectedOptionValue('Port')).toBe('/dev/cu.usbserial-110'));
    expect(button.disabled).toBe(false);
    act(() => useMachineStore.setState({ availablePorts: [
      ...availablePorts, port('/dev/cu.usbserial-110'), port('/dev/cu.usbserial-111'),
    ] }));
    expect(selectedOptionValue('Port')).toBe('');
    expect(button.disabled).toBe(true);
    act(() => useMachineStore.setState({ availablePorts: [port('/dev/cu.usbserial-111')] }));
    expect(selectedOptionValue('Port')).toBe('/dev/cu.usbserial-111');
    expect(connect).not.toHaveBeenCalled();
  });

  it('filters obvious non-machine ports in the Devices connection tab', async () => {
    useMachineStore.setState({
      sessionState: 'disconnected',
      connectedPort: null,
      availablePorts: [
        {
          port_name: '/dev/cu.debug-console',
          description: '',
          manufacturer: '',
          vid: null,
          pid: null,
        },
        {
          port_name: '/dev/cu.Bluetooth-Incoming-Port',
          description: '',
          manufacturer: '',
          vid: null,
          pid: null,
        },
        {
          port_name: '/dev/cu.usbmodem1101',
          description: 'GRBL Controller',
          manufacturer: 'OpenBuilds',
          vid: null,
          pid: null,
        },
      ],
      profiles: [],
      activeProfileId: null,
      loading: false,
      connect: vi.fn(),
      disconnect: vi.fn(),
      refreshPorts: vi.fn().mockResolvedValue(undefined),
      setActiveProfile: vi.fn().mockResolvedValue(undefined),
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);

    await waitFor(() => {
      expect(optionLabels('Port').some((label) => /\/dev\/cu\.usbmodem1101/.test(label))).toBe(true);
    });

    const hidden = optionLabels('Port').join('\n');
    expect(hidden).not.toMatch(/debug-console/);
    expect(hidden).not.toMatch(/Bluetooth-Incoming-Port/);

    fireEvent.click(screen.getByLabelText('Show all ports (2 hidden)'));

    const shown = optionLabels('Port').join('\n');
    expect(shown).toMatch(/debug-console/);
    expect(shown).toMatch(/Bluetooth-Incoming-Port/);
  });

  it('renders the connected port from machineStore in the dialog connection tab', async () => {
    useMachineStore.setState({
      sessionState: 'ready',
      connectedPort: '/dev/ttyUSB0',
      // full PortInfo shape matches backend serialization.
      availablePorts: [
        { port_name: '/dev/ttyUSB0', description: '', manufacturer: '', vid: null, pid: null },
      ],
      profiles: [],
      activeProfileId: null,
      loading: false,
      connect: vi.fn(),
      disconnect: vi.fn(),
      refreshPorts: vi.fn().mockResolvedValue(undefined),
      setActiveProfile: vi.fn().mockResolvedValue(undefined),
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);

    await waitFor(() => {
      expect(selectedOptionLabel('Port')).toContain('/dev/ttyUSB0');
    });
  });

  it('surfaces GRBL fetch errors instead of the fake empty state', async () => {
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'get_grbl_settings') {
        return Promise.reject(new Error('No active GRBL session'));
      }
      return Promise.resolve(null);
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('tab-grbl'));

    expect((await screen.findByTestId('grbl-error')).textContent).toContain(
      'No active GRBL session',
    );
    expect(screen.queryByText('No GRBL settings available')).toBeNull();
  });

  it('surfaces controller fetch errors instead of the fake empty state', async () => {
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'get_controller_info') {
        return Promise.reject(new Error('Controller info only available for GRBL sessions'));
      }
      return Promise.resolve(null);
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('tab-controller'));

    expect((await screen.findByTestId('controller-error')).textContent).toContain(
      'Controller info only available for GRBL sessions',
    );
    expect(screen.queryByText('No controller info available')).toBeNull();
  });

  it('saves an extended GRBL setting ID without truncating the command payload', async () => {
    useMachineStore.setState({ sessionState: 'ready' });
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'get_grbl_settings') {
        return Promise.resolve({ $65535: '1' });
      }
      return Promise.resolve(null);
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('tab-grbl'));

    await screen.findByText('$65535');
    const row = screen.getAllByTestId('grbl-setting-row').find((r) => r.dataset.key === '$65535');
    expect(row).not.toBeNull();
    fireEvent.change(within(row as HTMLElement).getByDisplayValue('1'), { target: { value: '2' } });
    fireEvent.click(screen.getByTestId('grbl-write-btn'));

    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith('set_grbl_setting', {
        key: 65535,
        value: 2,
      });
    });
  });

  it('does not coerce a partially numeric GRBL setting value', async () => {
    useMachineStore.setState({ sessionState: 'ready' });
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'get_grbl_settings') {
        return Promise.resolve({ $376: '1' });
      }
      return Promise.resolve(null);
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('tab-grbl'));

    await screen.findByText('$376');
    const row = screen.getAllByTestId('grbl-setting-row').find((r) => r.dataset.key === '$376');
    expect(row).not.toBeNull();
    fireEvent.change(within(row as HTMLElement).getByDisplayValue('1'), { target: { value: '2junk' } });
    fireEvent.click(screen.getByTestId('grbl-write-btn'));

    await screen.findByTestId('grbl-save-error');
    expect(mockInvoke.mock.calls.some(([command]) => command === 'set_grbl_setting')).toBe(false);
  });

  it('keeps the GRBL row editable and notifies when saving fails', async () => {
    useMachineStore.setState({ sessionState: 'ready' });
    const push = vi.fn();
    useNotificationStore.setState({ push });
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'get_grbl_settings') {
        return Promise.resolve({ $0: '10' });
      }
      if (cmd === 'set_grbl_setting') {
        return Promise.reject(new Error('No active GRBL session'));
      }
      return Promise.resolve(null);
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('tab-grbl'));

    await screen.findByText('$0');
    fireEvent.change(screen.getByDisplayValue('10'), { target: { value: '20' } });
    fireEvent.click(screen.getByTestId('grbl-write-btn'));

    await waitFor(() => {
      expect(push).toHaveBeenCalledWith('No active GRBL session', 'error');
    });
    expect(screen.getByDisplayValue('20')).toBeDefined();
    expect(screen.getByTestId('grbl-save-error').textContent).toContain('No active GRBL session');
  });

  it('prevents duplicate discovery bootstrap clicks while a candidate request is pending', async () => {
    const bootstrapProfileFromCandidate = vi.fn(() => new Promise<void>(() => {}));

    useMachineStore.setState({
      discoveryState: {
        phase: 'completed',
        status_text: 'Found Mock Laser',
        scanned_serial_count: 1,
        scanned_tcp_count: 0,
        scanned_usb_count: 0,
        started_at: '2026-03-20T12:00:00Z',
        completed_at: '2026-03-20T12:00:01Z',
        candidates: [
          {
            id: 'cand-1',
            controller_family: 'gcode',
            controller_model: 'grbl',
            transport_kind: 'serial',
            identity: {
              display_name: 'Mock Laser',
              manufacturer: null,
              serial_number: null,
              port_name: '/dev/tty.mock',
            },
            confidence: 0.95,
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
              supports_camera_alignment: true,
            },
            product_tier: null,
            evidence_state: null,
            status_text: 'Ready to connect',
            unsupported_reason: null,
          },
        ],
      },
      bootstrapProfileFromCandidate,
      connectCandidate: vi.fn().mockResolvedValue(undefined),
      refreshDiscoveryState: vi.fn().mockResolvedValue(undefined),
      startDiscovery: vi.fn().mockResolvedValue(undefined),
      cancelDiscovery: vi.fn().mockResolvedValue(undefined),
      loading: false,
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('tab-discovery'));

    const bootstrapButton = await screen.findByText('Bootstrap Profile');
    fireEvent.click(bootstrapButton);
    fireEvent.click(bootstrapButton);

    expect(bootstrapProfileFromCandidate).toHaveBeenCalledTimes(1);
  });

  it.each(['serial', 'usb_packet'] as const)('keeps %s discovery separate from live control', async (transport) => {
    const isBsl = transport === 'usb_packet';
    const candidateId = isBsl ? 'bsl-usb' : 'unknown-serial';
    const identity = isBsl
      ? { display_name: 'name from the backend', vendor_id: 0x04b4, product_id: 0x1004 }
      : { display_name: 'USB Serial Device', port_name: '/dev/ttyUSB0' };
    const unsupportedReason = isBsl ? 'reason from the backend' :
      "Beam Bench can't identify a controller from serial-port metadata alone.";
    const connectCandidate = vi.fn().mockResolvedValue(undefined);
    const bootstrapProfileFromCandidate = vi.fn().mockResolvedValue(undefined);

    useMachineStore.setState({
      discoveryState: {
        phase: 'completed',
        status_text: 'Listed 1 connection candidate(s)',
        scanned_serial_count: 1,
        scanned_tcp_count: 0,
        scanned_usb_count: 0,
        started_at: '2026-03-20T12:00:00Z',
        completed_at: '2026-03-20T12:00:01Z',
        candidates: [
          {
            id: candidateId,
            controller_family: 'unknown',
            controller_model: 'unknown',
            transport_kind: transport,
            identity,
            confidence: 0,
            capabilities: {
              can_home: false,
              can_jog: false,

              can_jog_continuous: false,
              can_unlock: false,
              can_pause_resume: false,
              can_set_origin: false,
              can_frame: false,
              can_run_job: false,

              reports_absolute_position: false,

              can_manual_fire: false,

              can_adjust_overrides: false,
              supports_rotary: false,
              supports_cylinder: false,
              supports_camera_alignment: false,
            },
            product_tier: 'unavailable',
            evidence_state: 'emulated',
            status_text: 'Detected serial port /dev/ttyUSB0 (controller unverified)',
            unsupported_reason: unsupportedReason,
          },
        ],
      },
      connectCandidate,
      bootstrapProfileFromCandidate,
      refreshDiscoveryState: vi.fn().mockResolvedValue(undefined),
      startDiscovery: vi.fn().mockResolvedValue(undefined),
      cancelDiscovery: vi.fn().mockResolvedValue(undefined),
      loading: false,
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('tab-discovery'));

    const connectButton = (await screen.findByRole('button', {
      name: 'Connect',
    })) as HTMLButtonElement;
    // A galvo laser row offers its own setup in place of a bare profile.
    const bootstrapButton = screen.getByRole('button', {
      name: isBsl ? 'Set up this laser' : 'Bootstrap Profile',
    }) as HTMLButtonElement;
    expect(screen.queryAllByRole('button', { name: 'Bootstrap Profile' })).toHaveLength(isBsl ? 0 : 1);
    // The BSL entry is worded by the interface so it follows the app language.
    const reason = screen.getByText(
      isBsl ? 'USB identification only. Live BSL control is not available.' : unsupportedReason,
    );
    if (isBsl) {
      expect(screen.getByText('BSL-family USB device (04b4:1004)')).toBeTruthy();
      expect(screen.queryByText('name from the backend')).toBeNull();
      expect(screen.queryByText('reason from the backend')).toBeNull();
      // The reason is a line under the row, readable while Connect is disabled.
      const describedBy = connectButton.getAttribute('aria-describedby');
      expect(document.getElementById(describedBy ?? '')?.textContent).toBe('USB identification only. Live BSL control is not available.');
      expect(connectButton.title).toBe('');
    }

    expect(connectButton.disabled).toBe(true);
    expect(connectButton.getAttribute('aria-describedby')).toBe(reason.id);
    expect(bootstrapButton.disabled).toBe(false);
    expect(screen.queryByText('0%')).toBeNull();

    if (isBsl) {
      mockInvoke.mockImplementation(async (cmd) => {
        if (cmd === 'discover_bsl_setup') {
          return { import_supported: false, board_read_supported: false, parameter_roots: [] };
        }
        if (cmd === 'add_basic_bsl') return { id: 'new-bsl', name: 'Gweike G3', firmware_type: 'bsl' };
        return cmd === 'get_machine_profiles' ? [] : null;
      });
      // A busy app must not turn the button into one that silently does nothing.
      act(() => useMachineStore.setState({ loading: true }));
      expect(bootstrapButton.disabled).toBe(false);
      act(() => useMachineStore.setState({ loading: false }));
    }
    fireEvent.click(connectButton);
    fireEvent.click(bootstrapButton);

    expect(connectCandidate).not.toHaveBeenCalled();
    if (isBsl) {
      // Setup opens in place. Nothing is saved until the owner adds the machine.
      const add = await screen.findByRole('button', { name: 'Add laser (status only)' });
      expect(bootstrapProfileFromCandidate).not.toHaveBeenCalled();
      // It opens on the laser's own row, where the click was.
      const row = screen.getByText('BSL-family USB device (04b4:1004)').closest('[data-testid="discovery-candidate"]');
      expect(row?.contains(screen.getByTestId('bsl-setup'))).toBe(true);
      expect(bootstrapButton.disabled).toBe(true);
      fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
      expect(screen.queryByTestId('bsl-setup')).toBeNull();
      expect(add.isConnected).toBe(false);
    } else {
      await waitFor(() => {
        expect(bootstrapProfileFromCandidate).toHaveBeenCalledWith(
          candidateId,
          identity.display_name,
        );
      });
    }
    const inspect = screen.queryByRole('button', { name: /BSL USB/ });
    if (isBsl) {
      expect(mockInvoke.mock.calls.some(([cmd]) => cmd === 'inspect_bsl_usb')).toBe(false);
      mockInvoke.mockImplementation(async (cmd) => cmd === 'inspect_bsl_usb' ? ['0x87 in bulk (512 bytes)'] : null);
      fireEvent.click(inspect!);
      expect(await screen.findByText('0x87 in bulk (512 bytes)')).toBeTruthy();
      expect(connectCandidate).not.toHaveBeenCalled();
    } else {
      expect(inspect).toBeNull();
    }
  });
  it('opens galvo setup when the wizard hands over a galvo laser', async () => {
    mockInvoke.mockImplementation(async (cmd) => {
      if (cmd === 'discover_bsl_setup') {
        return { import_supported: false, board_read_supported: false, parameter_roots: [] };
      }
      return cmd === 'get_machine_profiles' ? [] : null;
    });
    render(<DeviceSettingsDialog onClose={vi.fn()} initialSetup={{ kind: 'bsl_setup' }} />);
    expect(await screen.findByTestId('bsl-setup')).toBeTruthy();
    expect(screen.getByTestId('tab-profiles').getAttribute('aria-selected')).toBe('true');
    // Closed setup stays closed when the owner comes back to the tab.
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    await act(async () => { fireEvent.click(screen.getByTestId('tab-machine')); });
    await act(async () => { fireEvent.click(screen.getByTestId('tab-profiles')); });
    expect(screen.queryByTestId('bsl-setup')).toBeNull();
    await act(async () => { await new Promise((resolve) => setTimeout(resolve, 0)); });
  });

  it('opens galvo setup again on a second hand-over while the Profiles tab shows', async () => {
    const board = {
      vendor_id: 0x04b4, product_id: 0x1004, device_class: 0, device_subclass: 0, device_protocol: 0,
      manufacturer: null, product: 'ACMER', serial_number: null, bus_id: '1', port_numbers: [1],
      interfaces: [], known_hint: 'bsl_unverified',
    };
    mockInvoke.mockImplementation(async (cmd) => {
      if (cmd === 'discover_bsl_setup') {
        return { import_supported: false, board_read_supported: false, parameter_roots: [] };
      }
      if (cmd === 'onboarding_capture_baseline') return 1;
      if (cmd === 'onboarding_capture_attached') return {
        tier: 'known_protocol', summary_code: 'onboarding.triage.known_protocol', matched_adapter: 'bsl',
        diff: { usb_devices: [board], serial_ports: [], network_interfaces: [], cameras: [] },
        probe_transcript: [],
      };
      return cmd === 'get_machine_profiles' ? [profile] : null;
    });
    const profile = makeProfile({ name: 'Shop laser' });
    useMachineStore.setState({
      profiles: [profile], activeProfileId: profile.id, loadProfiles: vi.fn().mockResolvedValue(undefined),
    });
    render(<OnboardingHost><DeviceSettingsDialog onClose={vi.fn()} initialSetup={{ kind: 'bsl_setup' }} /></OnboardingHost>);
    await screen.findByTestId('bsl-setup');
    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(screen.queryByTestId('bsl-setup')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: /Shop laser/ }));
    const click = async (id: string) => {
      const button = await screen.findByTestId(id);
      await act(async () => { fireEvent.click(button); });
    };
    await click('machine-preset-laser-not-listed');
    await click('onboarding-scan-before-btn');
    await click('onboarding-scan-after-btn');
    await click('onboarding-setup-known-btn');
    expect(await screen.findByTestId('bsl-setup')).toBeTruthy();
    expect(screen.getByTestId('tab-profiles').getAttribute('aria-selected')).toBe('true');
  });

  it('shows the Connection tab once galvo setup has added the machine', async () => {
    mockInvoke.mockImplementation(async (cmd) => {
      if (cmd === 'discover_bsl_setup') {
        return { import_supported: false, board_read_supported: false, parameter_roots: [] };
      }
      if (cmd === 'add_basic_bsl') return { id: 'new-bsl', name: 'Gweike G3', firmware_type: 'bsl' };
      return cmd === 'get_machine_profiles' ? [] : null;
    });
    useMachineStore.setState({
      loading: false, refreshDiscoveryState: vi.fn().mockResolvedValue(undefined),
      startDiscovery: vi.fn().mockResolvedValue(undefined),
      discoveryState: {
        phase: 'completed', status_text: '', started_at: null, completed_at: null,
        scanned_serial_count: 0, scanned_tcp_count: 0, scanned_usb_count: 1,
        candidates: [{
          id: 'bsl-usb', controller_family: 'unknown', controller_model: 'unknown', transport_kind: 'usb_packet',
          identity: { display_name: 'name from the backend', vendor_id: 0x04b4, product_id: 0x1004 },
          confidence: 0, product_tier: 'unavailable', evidence_state: 'emulated',
          status_text: '', unsupported_reason: 'reason from the backend', capabilities: {
            can_home: false, can_jog: false, can_jog_continuous: false, can_unlock: false,
            can_pause_resume: false, can_set_origin: false, can_frame: false, can_run_job: false,
            reports_absolute_position: false, can_manual_fire: false, can_adjust_overrides: false,
            supports_rotary: false, supports_cylinder: false, supports_camera_alignment: false,
          },
        }],
      },
    });
    render(<DeviceSettingsDialog onClose={vi.fn()} initialTab="discovery" />);
    fireEvent.click(await screen.findByRole('button', { name: 'Set up this laser' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Add laser (status only)' }));
    // The Discovery tab looks the same before and after, so setup moves on to
    // the tab that shows the new machine.
    await waitFor(() => expect(screen.getByTestId('tab-connection').getAttribute('aria-selected')).toBe('true'));
    expect(mockInvoke).toHaveBeenCalledWith('add_basic_bsl', { name: 'Galvo laser', otherMachine: false });
    expect(screen.queryByTestId('bsl-setup')).toBeNull();
  });

  it('offers a status read where the computer can read status but cannot run jobs', async () => {
    mockInvoke.mockImplementation(async (cmd) => {
      if (cmd === 'bsl_status_available') return true;
      if (cmd === 'read_bsl_board_status') {
        return { connected: true, cache_ready: true, free_4k_blocks: 255, list_state: 'idle' };
      }
      return null;
    });
    const connectCandidate = vi.fn().mockResolvedValue(undefined);
    useMachineStore.setState({
      loading: false, connectCandidate, refreshDiscoveryState: vi.fn().mockResolvedValue(undefined),
      startDiscovery: vi.fn().mockResolvedValue(undefined),
      discoveryState: {
        phase: 'completed', status_text: '', started_at: null, completed_at: null,
        scanned_serial_count: 0, scanned_tcp_count: 0, scanned_usb_count: 1,
        candidates: [{
          id: 'bsl-usb', controller_family: 'unknown', controller_model: 'unknown', transport_kind: 'usb_packet',
          identity: { display_name: 'name from the backend', vendor_id: 0x04b4, product_id: 0x1004 },
          confidence: 0, product_tier: 'unavailable', evidence_state: 'emulated',
          status_text: '', unsupported_reason: 'reason from the backend', capabilities: {
            can_home: false, can_jog: false, can_jog_continuous: false, can_unlock: false,
            can_pause_resume: false, can_set_origin: false, can_frame: false, can_run_job: false,
            reports_absolute_position: false, can_manual_fire: false, can_adjust_overrides: false,
            supports_rotary: false, supports_cylinder: false, supports_camera_alignment: false,
          },
        }],
      },
    });
    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('tab-discovery'));
    expect(await screen.findByText(
      'Live board status is available on this computer. Jobs cannot be run from it yet.',
    )).toBeTruthy();
    expect(screen.queryByText(/Job control is Experimental/)).toBeNull();
    expect((screen.getByRole('button', { name: 'Connect' }) as HTMLButtonElement).disabled).toBe(true);
    expect(mockInvoke.mock.calls.some(([cmd]) => cmd === 'read_bsl_board_status')).toBe(false);
    fireEvent.click(screen.getByRole('button', { name: 'Read board status' }));
    expect((await screen.findByRole('status')).textContent).toContain('255 free 4 KiB blocks');
    expect(connectCandidate).not.toHaveBeenCalled();
  });

  it.each(['discovery', 'saved profile'])('connects the laser only on request from %s', async (entry) => {
    const startDiscovery = vi.fn().mockResolvedValue(undefined);
    const profile = makeProfile({ firmware_type: 'bsl' });
    const connectCandidate = vi.fn().mockResolvedValue(undefined);
    useMachineStore.setState({
      loading: false, connectCandidate, startDiscovery, refreshDiscoveryState: vi.fn().mockResolvedValue(undefined),
      ...(entry === 'saved profile' ? { profiles: [profile], activeProfileId: profile.id } : {}),
      discoveryState: {
        phase: 'completed', status_text: '', started_at: null, completed_at: null,
        scanned_serial_count: 0, scanned_tcp_count: 0, scanned_usb_count: 1,
        candidates: [{
          id: 'selected-port', controller_family: 'galvo', controller_model: 'bsl', transport_kind: 'usb_packet',
          identity: { display_name: 'BSL galvo laser (USB)', vendor_id: 0x04b4, product_id: 0x1004,
            product: 'SEA-LASER', usb_path: 'test / 3.2' },
          confidence: 1, product_tier: 'experimental', evidence_state: 'hardware_observed',
          status_text: '', unsupported_reason: null, capabilities: {
            can_home: false, can_jog: false, can_jog_continuous: false, can_unlock: false,
            can_pause_resume: false, can_set_origin: false, can_frame: false, can_run_job: false,
            reports_absolute_position: false, can_manual_fire: false, can_adjust_overrides: false,
            supports_rotary: false, supports_cylinder: false, supports_camera_alignment: false,
          },
        }],
      },
    });
    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    if (entry === 'discovery') {
      fireEvent.click(screen.getByTestId('tab-discovery'));
    } else {
      expect(startDiscovery).toHaveBeenCalledTimes(1);
      expect(screen.queryByText('Baud Rate')).toBeNull();
      expect(screen.queryByRole('button', { name: 'Bootstrap Profile' })).toBeNull();
    }
    expect(await screen.findByText('BSL galvo laser (USB)')).toBeTruthy();
    expect(screen.getByText(/Live board status is available/)).toBeTruthy();
    expect(connectCandidate).not.toHaveBeenCalled();
    await act(async () => { fireEvent.click(screen.getByRole('button', { name: 'Connect' })); });
    expect(connectCandidate).toHaveBeenCalledExactlyOnceWith('selected-port');
  });

  it('requires fresh consent for each E3 read and keeps the other board separate', async () => {
    mockInvoke.mockImplementation(async cmd => cmd === 'read_e3_status'
      ? { activity: 3, flag: 0, buffer_word: 32753 } : null);
    const e3: DiscoveryCandidate = {
      ...bslCandidate('e3', 'test / 3.1'),
      controller_family: 'unknown', controller_model: 'unknown', product_tier: 'unavailable',
      identity: { display_name: 'BSL-LASER', product: 'BSL-LASER', usb_path: 'test / 3.1', vendor_id: 0x7580, product_id: 0x0101 },
      unsupported_reason: 'Identification only',
    };
    useMachineStore.setState({
      loading: false, refreshDiscoveryState: vi.fn().mockResolvedValue(undefined),
      discoveryState: {
        phase: 'completed', status_text: '', started_at: null, completed_at: null,
        scanned_serial_count: 0, scanned_tcp_count: 0, scanned_usb_count: 2,
        candidates: [e3, bslCandidate('live-board', 'test / 3.2')],
      },
    });
    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('tab-discovery'));
    const rows = await screen.findAllByTestId('discovery-candidate');
    const passive = within(rows[0]);
    expect(passive.getByText(/7580:0101/)).toBeTruthy();
    expect(passive.getByText(/USB diagnostics only/)).toBeTruthy();
    const read = passive.getByRole('button', { name: 'Read status' }) as HTMLButtonElement;
    expect(read.disabled).toBe(true);
    expect(mockInvoke.mock.calls.filter(([cmd]) => cmd === 'read_e3_status')).toHaveLength(0);
    fireEvent.click(passive.getByRole('checkbox'));
    fireEvent.click(read);
    expect(await passive.findByText(/0x7ff1/)).toBeTruthy();
    expect(read.disabled).toBe(true);
    expect(mockInvoke.mock.calls.filter(([cmd]) => cmd === 'read_e3_status').map(call => call[1]))
      .toEqual([{ candidateId: 'e3' }]);
    expect(passive.queryByRole('button', { name: /Set up this laser|Bootstrap Profile/ })).toBeNull();
    expect((passive.getByRole('button', { name: 'Connect' }) as HTMLButtonElement).disabled).toBe(true);
    expect(within(rows[1]).getByRole('button', { name: 'Set up this laser' })).toBeTruthy();
  });

  it('opens galvo setup only under the board that was clicked when two are plugged in', async () => {
    mockInvoke.mockImplementation(async (cmd) => cmd === 'discover_bsl_setup'
      ? { import_supported: false, board_read_supported: false, parameter_roots: [] }
      : null);
    useMachineStore.setState({
      loading: false, refreshDiscoveryState: vi.fn().mockResolvedValue(undefined),
      discoveryState: {
        phase: 'completed', status_text: '', started_at: null, completed_at: null,
        scanned_serial_count: 0, scanned_tcp_count: 0, scanned_usb_count: 2,
        candidates: [bslCandidate('first-board', 'test / 3.1'), bslCandidate('second-board', 'test / 3.2')],
      },
    });
    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('tab-discovery'));
    const rows = await screen.findAllByTestId('discovery-candidate');
    expect(rows).toHaveLength(2);
    fireEvent.click(within(rows[1]).getByRole('button', { name: 'Set up this laser' }));
    await screen.findByRole('button', { name: 'Add laser (status only)' });
    expect(screen.getAllByTestId('bsl-setup')).toHaveLength(1);
    expect(rows[1].contains(screen.getByTestId('bsl-setup'))).toBe(true);
  });

  it('keeps galvo setup with its board across a new scan and lets go once the board is gone', async () => {
    mockInvoke.mockImplementation(async (cmd) => cmd === 'discover_bsl_setup'
      ? { import_supported: false, board_read_supported: false, parameter_roots: [] }
      : null);
    const scan = (...candidates: DiscoveryCandidate[]) => ({
      phase: 'completed' as const, status_text: '', started_at: null, completed_at: null,
      scanned_serial_count: 0, scanned_tcp_count: 0, scanned_usb_count: candidates.length, candidates,
    });
    useMachineStore.setState({
      loading: false, refreshDiscoveryState: vi.fn().mockResolvedValue(undefined),
      discoveryState: scan(bslCandidate('first-board', 'test / 3.1'), bslCandidate('second-board', 'test / 3.2')),
    });
    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('tab-discovery'));
    const rows = await screen.findAllByTestId('discovery-candidate');
    fireEvent.click(within(rows[1]).getByRole('button', { name: 'Set up this laser' }));
    await screen.findByRole('button', { name: 'Add laser (status only)' });
    // Every scan names the boards anew.
    act(() => useMachineStore.setState({
      discoveryState: scan(bslCandidate('first-again', 'test / 3.1'), bslCandidate('second-again', 'test / 3.2')),
    }));
    const rescanned = screen.getAllByTestId('discovery-candidate');
    expect(screen.getAllByTestId('bsl-setup')).toHaveLength(1);
    expect(rescanned[1].contains(screen.getByTestId('bsl-setup'))).toBe(true);
    act(() => useMachineStore.setState({ discoveryState: scan(bslCandidate('first-only', 'test / 3.1')) }));
    expect(screen.queryByTestId('bsl-setup')).toBeNull();
    expect((screen.getByRole('button', { name: 'Set up this laser' }) as HTMLButtonElement).disabled).toBe(false);
  });

  it('keeps the onboarding wizard accessible from Profiles even for an already-supported machine and starts on Scan', async () => {
    const g3Profile = makeProfile({
      id: 'g3-profile',
      name: 'Gweike G3',
      galvo: {
        field_width_mm: 110,
        field_height_mm: 110,
        swap_xy: false,
        flip_x: false,
        flip_y: false,
        sources: [],
      },
    });
    useMachineStore.setState({
      profiles: [g3Profile],
      activeProfileId: g3Profile.id,
      sessionState: 'disconnected',
    });
    mockInvoke.mockImplementation(async (cmd) => {
      if (cmd === 'get_machine_profiles') return [g3Profile];
      if (cmd === 'get_active_machine_profile') return g3Profile;
      return [];
    });
    try {
      render(<OnboardingHost><DeviceSettingsDialog onClose={vi.fn()} initialTab="profiles" /></OnboardingHost>);
      fireEvent.click(await screen.findByTestId('profiles-record-feature'));
      const wizard = await screen.findByTestId('laser-onboarding-dialog');
      expect(within(wizard).getByTestId('onboarding-scan-step')).toBeTruthy();
      expect(useOnboardingStore.getState().captureMode).toBe('followup');
      expect(useOnboardingStore.getState().dossier.brand_and_model).toBe('Gweike G3');
      expect(useOnboardingStore.getState().dossier.motion_kind).toBe('galvo');
    } finally {
      cleanup();
      useOnboardingStore.getState().reset();
    }
  });

  it('offers platform-specific escalation and quick handshake report when BSL connect fails', async () => {
    const originalPlatform = navigator.platform;
    const originalUserAgent = navigator.userAgent;
    Object.defineProperty(navigator, 'platform', { value: 'MacIntel', configurable: true });
    Object.defineProperty(navigator, 'userAgent', { value: 'Mozilla/5.0 (Mac OS X 14_0)', configurable: true });
    try {
      mockInvoke.mockImplementation(async (cmd) => {
        if (cmd === 'onboarding_galvo_setup') {
          return { fingerprint: null, shape: null, findings: ['step: connecting to the laser'], outcome: 'failed: [bsl_status_timeout] timed out' };
        }
        if (cmd === 'onboarding_stage_galvo_review') return null;
        return null;
      });
      const connectCandidate = vi.fn().mockImplementation(async () => {
        useMachineStore.setState({ error: '[bsl_status_timeout] timed out' });
      });
      useMachineStore.setState({
        loading: false,
        error: null,
        connectCandidate,
        refreshDiscoveryState: vi.fn().mockResolvedValue(undefined),
        discoveryState: {
          phase: 'completed', status_text: '', started_at: null, completed_at: null,
          scanned_serial_count: 0, scanned_tcp_count: 0, scanned_usb_count: 1,
          candidates: [bslCandidate('acmer-board', 'test / 3.2')],
        },
      });
      render(<OnboardingHost><DeviceSettingsDialog onClose={vi.fn()} /></OnboardingHost>);
      fireEvent.click(screen.getByTestId('tab-discovery'));
      await act(async () => {
        fireEvent.click(await screen.findByRole('button', { name: 'Connect' }));
      });
      const escalation = await screen.findByTestId('bsl-connect-escalation');
      expect(escalation.textContent).toMatch(/requires a Windows PC once/i);
      expect(screen.queryByTestId('bsl-connect-open-capture')).toBeNull();
      fireEvent.click(screen.getByTestId('bsl-connect-send-handshake'));
      expect(await screen.findByTestId('laser-onboarding-dialog')).toBeTruthy();
      expect(await screen.findByTestId('onboarding-review-step')).toBeTruthy();
    } finally {
      cleanup();
      useOnboardingStore.getState().reset();
      Object.defineProperty(navigator, 'platform', { value: originalPlatform, configurable: true });
      Object.defineProperty(navigator, 'userAgent', { value: originalUserAgent, configurable: true });
    }
  });

  it('names a readable galvo board in the app language, not the scanner\'s English', async () => {
    await i18n.changeLanguage('de');
    try {
      useMachineStore.setState({
        loading: false, refreshDiscoveryState: vi.fn().mockResolvedValue(undefined),
        discoveryState: {
          phase: 'completed', status_text: '', started_at: null, completed_at: null,
          scanned_serial_count: 0, scanned_tcp_count: 0, scanned_usb_count: 1,
          candidates: [bslCandidate('only-board', 'test / 3.2')],
        },
      });
      render(<DeviceSettingsDialog onClose={vi.fn()} />);
      fireEvent.click(screen.getByTestId('tab-discovery'));
      expect(await screen.findByText('BSL-Galvo-Laser (USB)')).toBeTruthy();
      expect(screen.queryByText('BSL galvo laser (USB)')).toBeNull();
    } finally {
      cleanup();
      await i18n.changeLanguage('en');
    }
  });

  it('offers detection and manual reporting for a missing JCZ board and can review a CO2 preset', async () => {
    const profile = makeProfile({ name: 'Existing machine' });
    const preset = { id: 'monport_k40', name: 'Monport K40 (GRBL 2.0 controller)', description: 'CO2' };
    useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id, sessionState: 'disconnected' });
    mockInvoke.mockImplementation(async command => {
      if (command === 'get_machine_profiles') return [profile];
      if (command === 'get_machine_profile_presets') return [preset];
      return [];
    });
    render(<OnboardingHost><DeviceSettingsDialog onClose={vi.fn()} /></OnboardingHost>);
    await chooseOptionByValue('Connection', 'usb_packet');
    await chooseOptionByValue('Controller', 'jcz_galvo');
    const card = within(await screen.findByTestId('galvo-connection-setup'));
    expect(await screen.findByText(/If your GRBL laser plugs in/)).toBeTruthy();
    expect(card.getByRole('button', { name: 'Send laser details' })).toBeTruthy();
    fireEvent.click(await card.findByRole('button', { name: 'Find your laser' }));
    const wizard = within(await screen.findByTestId('laser-onboarding-dialog'));
    fireEvent.change(wizard.getByLabelText('Search by brand or model'), { target: { value: 'k40' } });
    fireEvent.click(await wizard.findByRole('button', { name: /Monport K40/ }));
    expect(await screen.findByText('Choose or create a profile to review this preset.')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: /Existing machine/ }));
    await waitFor(() => expect(screen.getByTestId('machine-preset-select').textContent).toContain('Monport K40'));
    expect(mockInvoke.mock.calls.some(([cmd]) => ['apply_machine_profile_preset', 'begin_usb_controller_connection'].includes(cmd))).toBe(false);
  });

  it('connects a galvo board only after a source is chosen and the first-use warning is accepted', async () => {
    const profile = makeProfile({ name: 'Galvo', bed_width_mm: 110, bed_height_mm: 110 });
    const board = {
      bus_id: '20', device_address: 7, port_numbers: [1, 3], vendor_id: 0x9588, product_id: 0x9899,
      manufacturer: 'BJJCZ', product: 'USBLMCV4', needs_firmware: false, driver: null,
      windows_driver_compatible: null,
    };
    const usbRequests: Array<Record<string, unknown>> = [];
    useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id });
    mockInvoke.mockImplementation(async (command, args) => {
      if (command === 'list_serial_ports') return [];
      if (command === 'list_jcz_usb_devices') return [board];
      if (command === 'list_lihuiyu_usb_devices') return [];
      if (command === 'begin_usb_controller_connection') {
        usbRequests.push(args);
        if (!args.galvo.first_use_acknowledged) {
          throw '[galvo_first_use_acknowledgement_required] Read and accept the first-use warning.';
        }
        return {
          status: 'connected', session_state: 'ready',
          endpoint: { type: 'usb', device_id: 'usb-bus-20-ports-1.3', vendor_id: 0x9588, product_id: 0x9899 },
        };
      }
      if (command === 'get_machine_status') return { run_state: 'idle' };
      if (command === 'get_machine_profiles') return [profile];
      return null;
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} />);
    await chooseOptionByValue('Connection', 'usb_packet');
    await chooseOptionByValue('Controller', 'jcz_galvo');
    await waitFor(() => expect(mockInvoke).toHaveBeenCalledWith('list_jcz_usb_devices'));
    await waitFor(() => expect(optionLabels('USB device').some((label) => /USBLMCV4/.test(label))).toBe(true));
    expect(screen.getByTestId('galvo-connection-setup').textContent).toContain(
      'never been run on a physical machine',
    );

    // No laser source chosen yet: connecting is not possible.
    const connect = screen.getByRole('button', { name: 'Connect' }) as HTMLButtonElement;
    await waitFor(() => expect(selectedOptionValue('USB device')).not.toBe(''));
    expect(connect.disabled).toBe(true);
    fireEvent.click(connect);
    expect(usbRequests).toHaveLength(0);

    await chooseOptionByValue('Laser source', 'fiber');
    fireEvent.click(screen.getByTestId('galvo-setup-flip_y'));
    await waitFor(() => expect(connect.disabled).toBe(false));
    fireEvent.click(connect);

    // The first attempt never claims the warning was accepted.
    const warning = await screen.findByTestId('galvo-first-use-warning');
    expect(usbRequests).toHaveLength(1);
    expect(usbRequests[0].selection).toEqual({ mode: 'known_driver', driver: 'jcz_galvo' });
    expect(usbRequests[0].galvo).toEqual({
      source_kind: 'fiber', swap_xy: false, flip_x: false, flip_y: true,
      correction_file: null, first_use_acknowledged: false,
    });
    expect(warning.textContent).toContain('at your own risk');
    expect(useMachineStore.getState().sessionState).toBe('disconnected');

    fireEvent.click(screen.getByTestId('galvo-first-use-accept'));
    await screen.findByRole('button', { name: 'Disconnect' });
    expect(usbRequests).toHaveLength(2);
    expect(usbRequests[1].galvo).toEqual(
      expect.objectContaining({ source_kind: 'fiber', flip_y: true, first_use_acknowledged: true }),
    );
    expect(screen.queryByTestId('galvo-first-use-warning')).toBeNull();
  });

  it('auto-populates previous report ID only when a unique remembered laser matches the profile name', async () => {
    const profile = makeProfile({ name: 'ACMER PM 30W', firmware_type: 'bsl', galvo: { field_width_mm: 110, field_height_mm: 110, sources: [] } as never });
    useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id, sessionState: 'disconnected' });
    mockInvoke.mockImplementation(async (command) => {
      if (command === 'get_machine_profiles') return [profile];
      if (command === 'onboarding_list_lasers') {
        return [
          {
            id: 'laser-pm30',
            fingerprint: { key: 'usb:04b4:1004', transport: 'raw_usb', vendor_id: 0x04b4, product_id: 0x1004, generic_bridge: false },
            brand_and_model: 'ACMER PM 30W',
            first_seen: '2026-01-01T00:00:00Z',
            last_report_sent: '2026-01-01T00:00:00Z',
            last_report_id: 'r-acmer-30w',
            wave_done: 0,
            recordings_sent: [],
            steps_passed: [],
          },
          {
            id: 'laser-pm50',
            fingerprint: { key: 'usb:04b4:1004', transport: 'raw_usb', vendor_id: 0x04b4, product_id: 0x1004, generic_bridge: false },
            brand_and_model: 'ACMER PM 50W',
            first_seen: '2026-01-02T00:00:00Z',
            last_report_sent: '2026-01-02T00:00:00Z',
            last_report_id: 'r-acmer-50w',
            wave_done: 0,
            recordings_sent: [],
            steps_passed: [],
          },
        ];
      }
      return [];
    });

    render(<OnboardingHost><DeviceSettingsDialog onClose={vi.fn()} /></OnboardingHost>);
    fireEvent.click(screen.getByTestId('tab-profiles'));
    fireEvent.click(await screen.findByTestId('profiles-record-feature'));
    expect(await screen.findByTestId('laser-onboarding-dialog')).toBeTruthy();
    await waitFor(() => expect(useOnboardingStore.getState().evidence.previous).toBe('r-acmer-30w'));
    expect(useOnboardingStore.getState().captureMode).toBe('followup');
    cleanup();
    useOnboardingStore.getState().reset();
  });

  it('fetches the exact connect attempt record_id on failed BSL connect', async () => {
    const galvoSetupArgs: unknown[] = [];
    mockInvoke.mockImplementation(async (cmd, args) => {
      if (cmd === 'onboarding_galvo_setup') {
        galvoSetupArgs.push(args);
        return {
          record_id: args?.recordId ?? null,
          fingerprint: null,
          shape: null,
          findings: ['step: connecting to the laser'],
          outcome: 'failed: [bsl_status_timeout] timed out',
        };
      }
      return null;
    });
    const connectCandidate = vi.fn().mockImplementation(async () => {
      useMachineStore.setState({
        error: '[bsl_status_timeout] timed out',
        lastConnectRecordId: 'bsl-connect-exact-attempt',
      });
    });
    useMachineStore.setState({
      loading: false,
      error: null,
      lastConnectRecordId: null,
      connectCandidate,
      refreshDiscoveryState: vi.fn().mockResolvedValue(undefined),
      discoveryState: {
        phase: 'completed', status_text: '', started_at: null, completed_at: null,
        scanned_serial_count: 0, scanned_tcp_count: 0, scanned_usb_count: 1,
        candidates: [bslCandidate('acmer-board', 'test / 3.2')],
      },
    });
    render(<OnboardingHost><DeviceSettingsDialog onClose={vi.fn()} /></OnboardingHost>);
    fireEvent.click(screen.getByTestId('tab-discovery'));
    await act(async () => {
      fireEvent.click(await screen.findByRole('button', { name: 'Connect' }));
    });
    await screen.findByTestId('bsl-connect-escalation');
    expect(galvoSetupArgs).toEqual([{ recordId: 'bsl-connect-exact-attempt' }]);
  });

  it('does not auto-populate previous report ID when two remembered lasers share the same name even if only one has a report', async () => {
    const profile = makeProfile({
      name: 'ACMER PM 30W',
      firmware_type: 'bsl',
      galvo: { field_width_mm: 110, field_height_mm: 110, sources: [] } as never,
    });
    useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id, sessionState: 'disconnected' });
    mockInvoke.mockImplementation(async (command) => {
      if (command === 'get_machine_profiles') return [profile];
      if (command === 'onboarding_list_lasers') {
        return [
          {
            id: 'laser-a',
            fingerprint: { key: 'usb:04b4:1004', transport: 'raw_usb', vendor_id: 0x04b4, product_id: 0x1004, generic_bridge: false },
            brand_and_model: 'ACMER PM 30W',
            first_seen: '2026-01-01T00:00:00Z',
            last_report_sent: '2026-01-01T00:00:00Z',
            last_report_id: 'r-laser-a',
            wave_done: 0,
            recordings_sent: [],
            steps_passed: [],
          },
          {
            id: 'laser-b',
            fingerprint: { key: 'usb:04b4:1004', transport: 'raw_usb', vendor_id: 0x04b4, product_id: 0x1004, generic_bridge: false },
            brand_and_model: 'ACMER PM 30W',
            first_seen: '2026-01-02T00:00:00Z',
            last_report_sent: null,
            last_report_id: null,
            wave_done: 0,
            recordings_sent: [],
            steps_passed: [],
          },
        ];
      }
      return [];
    });

    render(<OnboardingHost><DeviceSettingsDialog onClose={vi.fn()} /></OnboardingHost>);
    fireEvent.click(screen.getByTestId('tab-profiles'));
    fireEvent.click(await screen.findByTestId('profiles-record-feature'));
    expect(await screen.findByTestId('laser-onboarding-dialog')).toBeTruthy();
    expect(useOnboardingStore.getState().captureMode).toBe('followup');
    expect(useOnboardingStore.getState().evidence.previous).toBeUndefined();
  });

  it('refreshes profiles on open in Machine tab so saving unrelated fields preserves saved camera alignment', async () => {
    const staleProfile = makeProfile({
      id: 'prof-cam',
      name: 'Laser With Camera',
      selected_camera_id: null,
      camera_alignment: null,
      notes: 'before',
    });
    const savedAlignment = {
      transform: { scale: 0.2, rotation_deg: 0, translation_x: 1, translation_y: 2 },
      image_width_px: 1920,
      image_height_px: 1080,
      rmse_mm: 0.1,
      quality_score: 0.98,
      solved_at: '2026-12-19T11:00:00Z',
    };
    const freshProfile = makeProfile({
      id: 'prof-cam',
      name: 'Laser With Camera',
      selected_camera_id: 'camera-native:uvc-046d-085c',
      selected_camera_name: 'Logitech C922',
      camera_alignment: savedAlignment,
      notes: 'before',
    });
    const loadProfiles = vi.fn().mockImplementation(async () => {
      useMachineStore.setState({ profiles: [freshProfile], activeProfileId: freshProfile.id });
    });
    const saveProfile = vi.fn().mockResolvedValue(undefined);
    useMachineStore.setState({
      profiles: [staleProfile],
      activeProfileId: staleProfile.id,
      loadProfiles,
      saveProfile,
    });

    render(<DeviceSettingsDialog initialTab="machine" onClose={vi.fn()} />);

    await waitFor(() => expect(loadProfiles).toHaveBeenCalledTimes(1));
    const widthInput = screen.getByLabelText('Bed Width (mm)') as HTMLInputElement;
    fireEvent.change(widthInput, { target: { value: '450' } });
    fireEvent.click(screen.getByRole('button', { name: 'Save' }));

    await waitFor(() => expect(saveProfile).toHaveBeenCalledTimes(1));
    expect(saveProfile).toHaveBeenCalledWith(
      expect.objectContaining({
        id: 'prof-cam',
        bed_width_mm: 450,
        selected_camera_id: 'camera-native:uvc-046d-085c',
        selected_camera_name: 'Logitech C922',
        camera_alignment: savedAlignment,
      }),
    );
  });

  it('restores the saved profile after confirming Discard for a BSL preset', async () => {
    const profile = makeProfile({ name: 'Saved machine' });
    useMachineStore.setState({
      profiles: [profile], loadProfiles: vi.fn().mockResolvedValue(undefined),
      refreshPorts: vi.fn().mockResolvedValue(undefined),
    });
    mockInvoke.mockImplementation(async (cmd) => {
      if (cmd === 'get_machine_profile_presets') return [
        { id: 'acmer_p2', name: 'ACMER P2' }, { id: 'acmer_s2', name: 'ACMER S2' },
      ];
      if (cmd === 'discover_bsl_setup') {
        return { import_supported: false, board_read_supported: false, parameter_roots: [] };
      }
      return [];
    });
    render(<OnboardingHost><DeviceSettingsDialog onClose={vi.fn()} initialTab="profiles" /></OnboardingHost>);
    fireEvent.click(await screen.findByRole('button', { name: /Saved machine/ }));
    const name = () => screen.getByLabelText('Name') as HTMLInputElement;
    fireEvent.change(name(), { target: { value: 'Unsaved machine' } });
    const selectS2 = async () => {
      fireEvent.click(screen.getByRole('button', { name: 'Set up galvo laser' }));
      const card = within(await screen.findByTestId('bsl-setup'));
      fireEvent.change(await card.findByLabelText('Name'), { target: { value: 'acmer s2' } });
      fireEvent.click(await card.findByRole('button', { name: /ACMER S2/ }));
    };
    await selectS2();
    fireEvent.click(await screen.findByRole('button', { name: 'Keep Editing' }));
    expect(name().value).toBe('Unsaved machine');
    expect(screen.getByTestId('machine-preset-select').textContent).toContain('ACMER P2');
    await selectS2();
    const discard = await screen.findByRole('button', { name: 'Discard' });
    await act(async () => { fireEvent.click(discard); });
    expect(name().value).toBe('Saved machine');
    expect(screen.getByTestId('machine-preset-select').textContent).toContain('ACMER S2');
    expect((screen.getByTestId('machine-preset-preview') as HTMLButtonElement).disabled).toBe(false);
    // The same preset can be requested again after starting another search.
    fireEvent.change(screen.getByLabelText('Search by brand or model'), { target: { value: 'P2' } });
    await selectS2();
    expect((screen.getByLabelText('Search by brand or model') as HTMLInputElement).value).toBe('');
    expect(mockInvoke.mock.calls.some(([cmd]) => cmd === 'apply_machine_profile_preset')).toBe(false);
  });

  it('passes the model typed in Discovery to the Windows capture wizard after a BSL read failure', async () => {
    const originalPlatform = navigator.platform;
    const originalUserAgent = navigator.userAgent;
    Object.defineProperty(navigator, 'platform', { value: 'Win32', configurable: true });
    Object.defineProperty(navigator, 'userAgent', { value: 'Windows NT 10.0', configurable: true });
    try {
      mockInvoke.mockImplementation(async (cmd) => {
        if (cmd === 'discover_bsl_setup') {
          return { import_supported: true, board_read_supported: true, parameter_roots: [] };
        }
        if (cmd === 'read_bsl_from_board') throw new Error('Could not read the board.');
        return null;
      });
      useMachineStore.setState({
        loading: false, refreshDiscoveryState: vi.fn().mockResolvedValue(undefined),
        discoveryState: {
          phase: 'completed', status_text: '', started_at: null, completed_at: null,
          scanned_serial_count: 0, scanned_tcp_count: 0, scanned_usb_count: 1,
          candidates: [bslCandidate('board', 'test / 3.2')],
        },
      });
      render(<OnboardingHost><DeviceSettingsDialog onClose={vi.fn()} initialTab="discovery" /></OnboardingHost>);
      fireEvent.click(await screen.findByRole('button', { name: 'Set up this laser' }));
      const card = within(await screen.findByTestId('bsl-setup'));
      fireEvent.change(await card.findByLabelText('Name'), { target: { value: ' acmer s2 ' } });
      const capture = await card.findByTestId('bsl-setup-open-capture');
      await act(async () => { fireEvent.click(capture); });
      const scan = within(await screen.findByTestId('onboarding-scan-step'));
      expect((scan.getByLabelText('Search by brand or model') as HTMLInputElement).value).toBe('acmer s2');
    } finally {
      cleanup();
      useOnboardingStore.getState().reset();
      Object.defineProperty(navigator, 'platform', { value: originalPlatform, configurable: true });
      Object.defineProperty(navigator, 'userAgent', { value: originalUserAgent, configurable: true });
    }
  });

  it.each([false, true])('guards a BSL review preset handover without applying it (dirty profile %s)', async (dirty) => {
    const profile = makeProfile({ name: 'Existing machine' });
    const s2Preset = { id: 'acmer_s2', name: 'ACMER S2 (4W / 7W / 12W / 20W)', description: 'GRBL' };
    useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id, sessionState: 'disconnected' });
    mockInvoke.mockImplementation(async (cmd) => {
      if (cmd === 'get_machine_profiles') return [profile];
      if (cmd === 'get_machine_profile_presets') return [s2Preset];
      if (cmd === 'discover_bsl_setup') {
        return { import_supported: false, board_read_supported: true, parameter_roots: [] };
      }
      if (cmd === 'read_bsl_from_board') {
        throw new Error('No galvo laser is connected over USB.');
      }
      if (cmd === 'onboarding_galvo_setup') {
        return {
          record_id: 'rec-s2',
          fingerprint: null,
          shape: null,
          findings: ['step: reading from the laser'],
          outcome: 'failed: No galvo laser is connected over USB.',
        };
      }
      if (cmd === 'onboarding_stage_galvo_review') return null;
      return [];
    });

    try {
      render(<OnboardingHost><DeviceSettingsDialog onClose={vi.fn()} initialTab="profiles" /></OnboardingHost>);
      if (dirty) {
        fireEvent.click(await screen.findByRole('button', { name: /Existing machine/ }));
        fireEvent.change(screen.getByLabelText('Name'), { target: { value: 'Draft name' } });
      }
      fireEvent.click(await screen.findByRole('button', { name: 'Set up galvo laser' }));
      const card = within(await screen.findByTestId('bsl-setup'));
      fireEvent.change(await card.findByLabelText('Name'), { target: { value: 'acmer s2' } });
      await card.findByText(/These presets are for moving heads/);
      fireEvent.click(await card.findByRole('button', { name: 'Send laser details' }));

      const wizard = within(await screen.findByTestId('laser-onboarding-dialog'));
      const presetBtn = await wizard.findByRole('button', { name: /ACMER S2 \(4W/ });
      expect(wizard.getByRole('button', { name: 'Find your laser' })).toBeTruthy();
      fireEvent.click(presetBtn);

      await waitFor(() => expect(screen.queryByTestId('laser-onboarding-dialog')).toBeNull());
      expect(screen.queryByTestId('bsl-setup')).toBeNull();
      if (dirty) {
        expect((screen.getByLabelText('Name') as HTMLInputElement).value).toBe('Draft name');
        fireEvent.click(await screen.findByRole('button', { name: 'Discard' }));
        expect((screen.getByLabelText('Name') as HTMLInputElement).value).toBe('Existing machine');
      } else {
        expect(await screen.findByText('Choose or create a profile to review this preset.')).toBeTruthy();
        fireEvent.click(screen.getByRole('button', { name: /Existing machine/ }));
      }
      await waitFor(() => expect(screen.getByTestId('machine-preset-select').textContent).toContain('ACMER S2'));
      expect(mockInvoke.mock.calls.some(([cmd]) => cmd === 'apply_machine_profile_preset')).toBe(false);
    } finally {
      cleanup();
      useOnboardingStore.getState().reset();
    }
  });

  it('shows the Aliencell Wi-Fi physical-button safety notice and defaults port to 6688', async () => {
    const profile = makeProfile({
      id: 'prof-aliencell',
      name: 'Aliencell X1 (Wi-Fi)',
      firmware_type: 'aliencell_wifi',
      preset_id: 'aliencell_x1_wifi',
      bed_width_mm: 610,
      bed_height_mm: 465,
    });
    useMachineStore.setState({
      profiles: [profile],
      activeProfileId: profile.id,
      loadProfiles: vi.fn().mockResolvedValue(undefined),
      refreshPorts: vi.fn().mockResolvedValue(undefined),
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} initialTab="connection" />);

    const notice = await screen.findByTestId('aliencell-wifi-safety-notice');
    expect(notice.textContent).toContain('physical start button');
    expect(notice.textContent).toContain('Software Stop, Pause, and Jog are not supported over Wi-Fi');
    expect((screen.getByTestId('device-settings-network-port') as HTMLInputElement).value).toBe('6688');
  });

  it('exposes Laser Pointer Offset fields for gantry profiles and hides them for galvo profiles', async () => {
    const saveProfile = vi.fn().mockResolvedValue(undefined);
    const gantry = makeProfile({
      id: 'prof-gantry',
      name: 'Diode Crosshair',
      firmware_type: 'grbl',
      enable_laser_offset: false,
      laser_offset_x: 0,
      laser_offset_y: 0,
    });
    useMachineStore.setState({
      profiles: [gantry],
      activeProfileId: gantry.id,
      saveProfile,
      loadProfiles: vi.fn().mockResolvedValue(undefined),
      refreshPorts: vi.fn().mockResolvedValue(undefined),
    });

    const { unmount } = render(<DeviceSettingsDialog onClose={vi.fn()} initialTab="machine" />);
    const toggle = screen.getByRole('checkbox', { name: 'Enable Laser Pointer Offset' });
    expect(screen.queryByLabelText('Pointer X Offset (mm)')).toBeNull();
    fireEvent.click(toggle);

    const xInput = screen.getByLabelText('Pointer X Offset (mm)') as HTMLInputElement;
    const yInput = screen.getByLabelText('Pointer Y Offset (mm)') as HTMLInputElement;
    fireEvent.change(xInput, { target: { value: '-16' } });
    fireEvent.change(yInput, { target: { value: '4.5' } });
    fireEvent.click(screen.getByTestId('machine-save-btn'));

    await waitFor(() => expect(saveProfile).toHaveBeenCalled());
    const saved = saveProfile.mock.calls[0][0] as MachineProfile;
    expect(saved.enable_laser_offset).toBe(true);
    expect(saved.laser_offset_x).toBeCloseTo(-16, 6);
    expect(saved.laser_offset_y).toBeCloseTo(4.5, 6);
    unmount();

    const galvo = makeProfile({
      id: 'prof-bsl',
      name: 'BSL Galvo',
      firmware_type: 'bsl',
      enable_laser_offset: false,
    });
    useMachineStore.setState({
      profiles: [galvo],
      activeProfileId: galvo.id,
      saveProfile: vi.fn().mockResolvedValue(undefined),
      loadProfiles: vi.fn().mockResolvedValue(undefined),
      refreshPorts: vi.fn().mockResolvedValue(undefined),
    });
    render(<DeviceSettingsDialog onClose={vi.fn()} initialTab="machine" />);
    expect(screen.queryByTestId('laser-offset-fields')).toBeNull();
  });

  it('shows xTool D1 Pointer Alignment quick-preset chips only on D1 profiles and saves selected offsets', async () => {
    const saveProfile = vi.fn().mockResolvedValue(undefined);
    const grbl = makeProfile({
      id: 'prof-grbl',
      name: 'Generic GRBL',
      firmware_type: 'grbl',
      enable_laser_offset: false,
      laser_offset_x: 0,
      laser_offset_y: 0,
    });
    useMachineStore.setState({
      profiles: [grbl],
      activeProfileId: grbl.id,
      saveProfile,
      loadProfiles: vi.fn().mockResolvedValue(undefined),
      refreshPorts: vi.fn().mockResolvedValue(undefined),
    });

    const { unmount } = render(<DeviceSettingsDialog onClose={vi.fn()} initialTab="machine" />);
    expect(screen.queryByTestId('xtool-d1-pointer-presets')).toBeNull();
    unmount();

    const d1 = makeProfile({
      id: 'prof-d1',
      name: 'xTool D1 Pro 20W (USB)',
      firmware_type: 'xtool_d1',
      preset_id: 'xtool_d1_pro_20w_usb',
      enable_laser_offset: false,
      laser_offset_x: 0,
      laser_offset_y: 0,
    });
    useMachineStore.setState({
      profiles: [d1],
      activeProfileId: d1.id,
      saveProfile,
      loadProfiles: vi.fn().mockResolvedValue(undefined),
      refreshPorts: vi.fn().mockResolvedValue(undefined),
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} initialTab="machine" />);
    expect(screen.getByTestId('xtool-d1-pointer-presets')).toBeTruthy();

    fireEvent.click(screen.getByTestId('xtool-d1-pointer-preset-crosshair_5w_10w_20w'));
    expect((screen.getByLabelText('Pointer X Offset (mm)') as HTMLInputElement).value).toBe('-16');
    expect((screen.getByLabelText('Pointer Y Offset (mm)') as HTMLInputElement).value).toBe('0');

    fireEvent.click(screen.getByTestId('xtool-d1-pointer-preset-crosshair_pro_40w'));
    expect((screen.getByLabelText('Pointer X Offset (mm)') as HTMLInputElement).value).toBe('0');
    expect((screen.getByLabelText('Pointer Y Offset (mm)') as HTMLInputElement).value).toBe('-21');

    fireEvent.click(screen.getByTestId('machine-save-btn'));
    await waitFor(() => expect(saveProfile).toHaveBeenCalledTimes(1));
    const saved40w = saveProfile.mock.calls[0][0] as MachineProfile;
    expect(saved40w.enable_laser_offset).toBe(true);
    expect(saved40w.laser_offset_x).toBeCloseTo(0, 6);
    expect(saved40w.laser_offset_y).toBeCloseTo(-21, 6);

    fireEvent.click(screen.getByTestId('xtool-d1-pointer-preset-laser_spot'));
    expect(screen.queryByLabelText('Pointer X Offset (mm)')).toBeNull();
    fireEvent.click(screen.getByTestId('machine-save-btn'));
    await waitFor(() => expect(saveProfile).toHaveBeenCalledTimes(2));
    const savedSpot = saveProfile.mock.calls[1][0] as MachineProfile;
    expect(savedSpot.enable_laser_offset).toBe(false);
    expect(savedSpot.laser_offset_x).toBe(0);
    expect(savedSpot.laser_offset_y).toBe(0);
  });

  it('exposes ruida_table_axis in MachineTab and hides GRBL-only Output policy and fire button on Ruida', async () => {
    const profile = makeProfile({
      id: 'prof-ruida',
      name: 'Ruida 6442S',
      firmware_type: 'ruida',
      ruida_table_axis: 'disabled',
    });
    const saveProfile = vi.fn().mockResolvedValue(undefined);
    useMachineStore.setState({
      profiles: [profile],
      activeProfileId: profile.id,
      saveProfile,
      loadProfiles: vi.fn().mockResolvedValue(undefined),
      refreshPorts: vi.fn().mockResolvedValue(undefined),
    });

    render(<DeviceSettingsDialog onClose={vi.fn()} initialTab="machine" />);

    const tab = await screen.findByTestId('machine-tab');
    expect(within(tab).getByLabelText('Ruida lift table axis')).toBeTruthy();
    expect(within(tab).queryByText('Output policy')).toBeNull();
    expect(within(tab).queryByText('Enable laser fire button')).toBeNull();
    expect(within(tab).queryByText('Laser on when framing')).toBeNull();
    expect(within(tab).queryByLabelText(/Lift table feed/)).toBeNull();

    await chooseOptionByValue('Ruida lift table axis', 'u');
    expect(within(tab).getByRole('spinbutton', { name: /Lift table feed/ })).toBeTruthy();

    fireEvent.click(within(tab).getByTestId('machine-save-btn'));
    await waitFor(() => expect(saveProfile).toHaveBeenCalledOnce());
    expect(saveProfile.mock.calls[0][0]).toMatchObject({
      ruida_table_axis: 'u',
      supports_z_moves: false,
    });
  });
});
