/**
 * Devices dialog parity: every control of the Devices dialog must survive the
 * restyle with its name, test id and gates. Queries use role and accessible
 * name, label, text or test id only, never DOM position or classes, so the
 * dialog can be restyled without touching this file. Each machine-specific
 * variant (network, USB, galvo, rotary, G-code air assist, BSL, remote host,
 * controller challenge) renders at least once.
 */
import '@testing-library/jest-dom/vitest';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { DeviceSettingsDialog } from '../DeviceSettingsDialog';
import { useMachineStore } from '../../../stores/machineStore';
import { useAppStore } from '../../../stores/appStore';
import { useRemoteHostStore } from '../../../stores/remoteHostStore';
import { useNotificationStore } from '../../../stores/notificationStore';
import type { DiscoveryCandidate, JczUsbDeviceInfo, MachineProfile } from '../../../types/machine';
import { STATE_TONE_DOT_CLASS } from '../../machine/stateColors';
import { makeAppSettings } from '../../../test-utils/projectFixtures';
import { chooseOptionByValue, optionLabels } from '../../../test-utils/selectHelpers';
import i18n, { DEFAULT_LOCALE } from '../../../i18n';

const mockInvoke = vi.fn();
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => mockInvoke(...args) }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));
vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn().mockResolvedValue(null), save: vi.fn().mockResolvedValue(null) }));

const initialMachineState = useMachineStore.getState();
const initialAppState = useAppStore.getState();
const initialNotificationState = useNotificationStore.getState();

function makeProfile(overrides: Partial<MachineProfile> = {}): MachineProfile {
  return {
    id: 'prof-1', name: 'Test Machine', bed_width_mm: 400, bed_height_mm: 300,
    max_speed_mm_min: 3000, max_power_percent: 100, s_value_max: 1000, homing_enabled: true,
    default_baud_rate: 115200, firmware_type: 'GRBL', notes: '', origin: 'top_left',
    laser_offset_x: 0, laser_offset_y: 0, enable_laser_offset: false, swap_xy: false,
    selected_camera_id: null, camera_calibration: null, camera_alignment: null,
    job_checklist: false, frame_continuously: false, laser_on_when_framing: false,
    tab_pulse_width_ms: 0, cnc_machine: false, use_constant_power: false, emit_s_every_g1: false,
    use_g0_for_overscan: true, scanning_offsets: [{ speed_mm_min: 1000, offset_mm: 0.1 }],
    enable_scanning_offset: true, dot_width_mm: 0.1, enable_dot_width: true,
    rotary_enabled: false, rotary_type: 'roller', rotary_axis: 'y', rotary_mm_per_rotation: 50,
    rotary_roller_diameter_mm: 16, rotary_object_diameter_mm: 75, rotary_reverse_direction: false,
    enable_laser_fire_button: true, default_fire_power_percent: 1,
    ...overrides,
  };
}

const galvoProfile = makeProfile({
  id: 'galvo-1', name: 'Galvo Machine', firmware_type: 'offline',
  galvo: {
    field_width_mm: 110, field_height_mm: 110, swap_xy: false, flip_x: false, flip_y: false,
    sources: [{ id: 'fiber', kind: 'fiber' }],
  },
});

const port = (port_name: string) => ({ port_name, description: '', manufacturer: '', vid: null, pid: null });

const jczBoard: JczUsbDeviceInfo = {
  bus_id: '20', device_address: 7, port_numbers: [1, 3], vendor_id: 0x9588, product_id: 0x9899,
  manufacturer: 'BJJCZ', product: 'USBLMCV4', needs_firmware: true, driver: null, windows_driver_compatible: null,
};

function candidate(overrides: Partial<DiscoveryCandidate> = {}): DiscoveryCandidate {
  return {
    id: 'cand-1', controller_family: 'gcode', controller_model: 'grbl', transport_kind: 'serial',
    identity: { display_name: 'USB Serial Device', port_name: '/dev/ttyUSB0' },
    confidence: 0.9,
    capabilities: {
      can_home: true, can_jog: true, can_jog_continuous: false, can_unlock: true, can_pause_resume: true,
      can_set_origin: true, can_frame: true, can_run_job: true, reports_absolute_position: true,
      can_manual_fire: false, can_adjust_overrides: true, supports_rotary: false, supports_cylinder: false,
      supports_camera_alignment: false,
    },
    product_tier: 'supported', evidence_state: 'verified', status_text: 'GRBL 1.1h detected',
    unsupported_reason: null,
    ...overrides,
  } as DiscoveryCandidate;
}

function setStore(profile: MachineProfile | null, extra: Record<string, unknown> = {}) {
  useMachineStore.setState({
    profiles: profile ? [profile] : [],
    activeProfileId: profile?.id ?? null,
    sessionState: 'disconnected',
    connectedPort: null,
    availablePorts: [port('/dev/ttyUSB0'), port('/dev/cu.Bluetooth-Incoming-Port')],
    availableLihuiyuUsbDevices: [],
    availableJczUsbDevices: [],
    loading: false,
    error: null,
    controllerConnectionChallenge: null,
    galvoFirstUsePrompt: null,
    refreshPorts: vi.fn().mockResolvedValue(undefined),
    refreshLihuiyuUsbDevices: vi.fn().mockResolvedValue(undefined),
    refreshJczUsbDevices: vi.fn().mockResolvedValue(undefined),
    loadProfiles: vi.fn().mockResolvedValue(undefined),
    refreshDiscoveryState: vi.fn().mockResolvedValue(undefined),
    startDiscovery: vi.fn().mockResolvedValue(undefined),
    cancelDiscovery: vi.fn().mockResolvedValue(undefined),
    saveProfile: vi.fn().mockResolvedValue(undefined),
    ...extra,
  });
}

async function renderDialog(tab?: string) {
  await act(async () => { render(<DeviceSettingsDialog onClose={vi.fn()} />); });
  if (tab) await act(async () => { fireEvent.click(screen.getByTestId(`tab-${tab}`)); });
}

const button = (name: string | RegExp) => screen.getByRole('button', { name });
const checkbox = (name: string | RegExp) => screen.getByRole('checkbox', { name });
const combobox = (name: string | RegExp) => screen.getByRole('combobox', { name });
const spin = (name: string | RegExp) => screen.getByRole('spinbutton', { name });

beforeEach(() => {
  mockInvoke.mockReset();
  mockInvoke.mockImplementation(async (cmd: string) => {
    if (cmd === 'get_machine_profile_presets') {
      return [{ id: 'preset-a', name: 'Preset A', description: 'Preset A description', advisory_text: null }];
    }
    if (cmd === 'get_grbl_settings') return { $30: '1000', $110: '6000' };
    if (cmd === 'get_controller_info') return { Firmware: 'GRBL 1.1h' };
    if (cmd === 'discover_bsl_setup') return { import_supported: false, board_read_supported: false, parameter_roots: [] };
    return null;
  });
  useRemoteHostStore.setState({ enabled: false, busy: false });
  useAppStore.setState({ settings: makeAppSettings({ display_unit: 'mm', speed_time_unit: 'minutes' }) });
});

afterEach(() => {
  cleanup();
  useRemoteHostStore.setState({ enabled: false, busy: false });
  useMachineStore.setState(initialMachineState, true);
  useAppStore.setState(initialAppState, true);
  useNotificationStore.setState(initialNotificationState, true);
});

describe('Devices dialog parity: frame', () => {
  it('keeps the frame, every tab, the scroll region and the close guard', async () => {
    setStore(makeProfile());
    await renderDialog();
    expect(screen.getByTestId('device-settings-dialog')).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Devices' })).toBeInTheDocument();
    for (const id of ['connection', 'machine', 'grbl', 'controller', 'discovery', 'profiles']) {
      expect(screen.getByTestId(`tab-${id}`)).toBeInTheDocument();
    }
    expect(screen.getByRole('tab', { name: 'Connection' })).toHaveAttribute('aria-selected', 'true');
    expect(screen.getByTestId('device-settings-scroll-region')).toBeInTheDocument();
    expect(button('Close')).toBeInTheDocument();

    await act(async () => { fireEvent.click(screen.getByTestId('tab-machine')); });
    fireEvent.change(spin('Bed Width (mm)'), { target: { value: '500' } });
    fireEvent.click(button('Close'));
    const prompt = screen.getByRole('alert');
    expect(prompt).toHaveTextContent('Save machine profile changes before closing?');
    for (const name of ['Keep Editing', 'Discard', 'Save & Close']) {
      expect(within(prompt).getByRole('button', { name })).toBeInTheDocument();
    }
  });

  it('hides the GRBL tab for a galvo profile', async () => {
    setStore(galvoProfile);
    await renderDialog();
    expect(screen.queryByTestId('tab-grbl')).toBeNull();
  });
});

describe('Devices dialog parity: Connection tab', () => {
  it('keeps every serial control of a GRBL profile', async () => {
    setStore(makeProfile());
    await renderDialog();
    expect(screen.getByTestId('connection-tab')).toBeInTheDocument();
    expect(combobox('Laser connection')).toBeInTheDocument();
    expect(optionLabels('Connection')).toEqual([
      'Serial (USB / COM port)', 'Network (Wi-Fi / Ethernet)', 'Direct USB',
    ]);
    expect(combobox('Port')).toBeInTheDocument();
    expect(checkbox('Show all ports (1 hidden)')).toBeInTheDocument();
    expect(combobox('Baud Rate')).toBeInTheDocument();
    expect(screen.getByTestId('controller-choice-controls')).toBeInTheDocument();
    expect(combobox('Controller')).toBeInTheDocument();
    expect(combobox('Profile')).toBeInTheDocument();
    expect(button('Connect')).toBeInTheDocument();
    expect(screen.getByTestId('device-settings-connection-dot').className).toContain(
      STATE_TONE_DOT_CLASS.neutral.split(' ')[0],
    );
    expect(screen.getByText('Disconnected')).toBeInTheDocument();

    // Manual connection, folded as today.
    fireEvent.click(screen.getByText('Manual connection'));
    expect(screen.getByRole('radio', { name: 'GRBL-compatible (GRBL, grblHAL, FluidNC)' })).toBeInTheDocument();
    expect(checkbox('S1000 is the maximum power of my controller ($30)')).toBeInTheDocument();
    expect(screen.getByText(/Stop, Emergency Stop and the other safety checks/)).toBeInTheDocument();
    expect(button('Connect manually')).toBeDisabled();
  });

  it('names the port and USB refresh buttons by their old titles', async () => {
    setStore(makeProfile());
    await renderDialog();
    expect(button('Refresh ports')).toBeEnabled();
    await chooseOptionByValue('Connection', 'usb_packet');
    expect(button('Refresh USB devices')).toBeEnabled();
  });

  it('shows the connection error and Disconnect while connected', async () => {
    setStore(makeProfile(), { error: 'Port busy' });
    await renderDialog();
    expect(screen.getByTestId('device-settings-connection-error')).toHaveTextContent('Port busy');
    act(() => useMachineStore.setState({ sessionState: 'ready', connectedPort: '/dev/ttyUSB0' }));
    expect(button('Disconnect')).toBeEnabled();
    expect(screen.getByText('Ready')).toBeInTheDocument();
    expect(screen.queryByText('Manual connection')).toBeNull();
  });

  it('keeps the network host and port', async () => {
    setStore(makeProfile());
    await renderDialog();
    await chooseOptionByValue('Connection', 'tcp');
    expect(screen.getByTestId('device-settings-network-host')).toHaveAccessibleName('Host');
    expect(screen.getByTestId('device-settings-network-port')).toBeInTheDocument();
    expect(spin('TCP port')).toBeInTheDocument();
    expect(screen.queryByText('Manual connection')).toBeNull();
  });

  it('keeps the USB device list, its refresh and hint', async () => {
    setStore(makeProfile());
    await renderDialog();
    await chooseOptionByValue('Connection', 'usb_packet');
    expect(combobox('USB device')).toBeInTheDocument();
    expect(screen.getByText(/If your GRBL laser plugs in by USB/)).toBeInTheDocument();
  });

  it('keeps the galvo connection setup, its notes and the first-use warning', async () => {
    setStore(makeProfile(), { availableJczUsbDevices: [jczBoard] });
    await renderDialog();
    await chooseOptionByValue('Connection', 'usb_packet');
    await chooseOptionByValue('Controller', 'jcz_galvo');
    const setup = await screen.findByTestId('galvo-connection-setup');
    expect(setup).toHaveTextContent('never been run on a physical machine');
    await waitFor(() => expect(screen.getByTestId('galvo-needs-firmware')).toBeInTheDocument());
    expect(combobox('Laser source')).toBeInTheDocument();
    expect(screen.getByText(/Field size: 400 x 300 mm/)).toBeInTheDocument();
    for (const key of ['swap_xy', 'flip_x', 'flip_y']) {
      expect(screen.getByTestId(`galvo-setup-${key}`)).toBeInTheDocument();
    }
    expect(checkbox('Swap X and Y')).toBeInTheDocument();
    expect(screen.getByText(/If the pointer frame comes out mirrored/)).toBeInTheDocument();
    expect(screen.getByTestId('galvo-correction-file')).toBeInTheDocument();
    expect(button('Choose file')).toBeInTheDocument();
    expect(button('Connect')).toBeDisabled();

    act(() => useMachineStore.setState({
      galvoFirstUsePrompt: { device: { ...jczBoard, needs_firmware: false }, options: {
        source_kind: 'fiber', swap_xy: false, flip_x: false, flip_y: false, correction_file: null,
        first_use_acknowledged: false,
      } },
    }));
    const warning = screen.getByRole('alertdialog');
    expect(warning).toHaveAttribute('data-testid', 'galvo-first-use-warning');
    expect(warning).toHaveTextContent('Use it at your own risk');
    expect(within(warning).getByTestId('galvo-first-use-accept')).toHaveAccessibleName('I understand, connect');
    expect(within(warning).getByRole('button', { name: 'Cancel' })).toBeInTheDocument();
  });

  it('keeps the controller challenge and its decisions', async () => {
    setStore(makeProfile(), {
      controllerSelection: { mode: 'known_driver', driver: 'grbl' },
      controllerConnectionChallenge: {
        status: 'challenge', attempt_id: 'attempt-1',
        endpoint: { type: 'serial', port_name: '/dev/ttyUSB0', baud_rate: 115200 },
        detected_identity: { family: 'gcode', model: 'fluid_nc', firmware_identity: 'FluidNC', firmware_version: '4.0.3', evidence: [] },
        resolution: {
          outcome: 'mismatch_decision_required',
          selected: { mode: 'known_driver', driver: 'grbl' },
          detected_identity: { family: 'gcode', model: 'fluid_nc', firmware_identity: 'FluidNC', firmware_version: '4.0.3', evidence: [] },
          detected_driver: 'fluid_nc', can_remember_override: false, invalidated_override_reason: null,
          allowed_decisions: ['use_detected', 'continue_selected_experimentally', 'cancel'],
          override_update: { action: 'keep' },
        },
      },
    });
    await renderDialog();
    const challenge = screen.getByTestId('controller-choice-challenge');
    expect(challenge).toHaveTextContent('Detected: FluidNC 4.0.3');
    for (const name of ['Use detected FluidNC', 'Continue as Experimental', 'Cancel']) {
      expect(within(challenge).getByRole('button', { name })).toBeInTheDocument();
    }
    expect(button('Connect')).toBeDisabled();
  });

  it('keeps the remote host notice in place of local controls', async () => {
    useRemoteHostStore.setState({ enabled: true });
    setStore(makeProfile());
    await renderDialog();
    expect(combobox('Laser connection')).toBeInTheDocument();
    expect(screen.getByText('Use the Laser panel to control the remote host.')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Connect' })).toBeNull();
  });

  it('keeps the BSL profile variant: profile, discovery and Disconnect', async () => {
    const bsl = makeProfile({ id: 'bsl-1', name: 'Galvo laser', firmware_type: 'bsl' });
    setStore(bsl, { error: 'BSL failed' });
    await renderDialog();
    expect(combobox('Laser connection')).toBeInTheDocument();
    expect(combobox('Profile')).toBeInTheDocument();
    expect(screen.getByTestId('discovery-tab')).toBeInTheDocument();
    expect(screen.getByRole('alert')).toHaveTextContent('BSL failed');
    act(() => useMachineStore.setState({ sessionState: 'ready' }));
    expect(button('Disconnect')).toBeEnabled();
    expect(screen.getByText('Ready')).toBeInTheDocument();
  });

  it('keeps one height button when the laser connects and disconnects with the dialog open', async () => {
    const platform = vi.spyOn(window.navigator, 'platform', 'get').mockReturnValue('MacIntel');
    const errors = vi.spyOn(console, 'error').mockImplementation(() => {});
    try {
      setStore(makeProfile({
        id: 'bsl-1', name: 'Galvo laser', firmware_type: 'bsl',
        galvo: {
          field_width_mm: 110, field_height_mm: 110, sources: [{ id: 'fiber', kind: 'fiber', name: 'Fiber' }],
          g3_lift_half_mm_pulses: 400, g3_z_axis_index: 1,
          g3_import: { schema_version: 1, imported_at: '', provenance: [], unresolved: [] },
        } as never,
      }));
      await renderDialog();
      const heights = () => screen.queryAllByRole('button', { name: 'Calibrate height' });
      expect(heights()).toHaveLength(0);
      for (let connection = 0; connection < 2; connection += 1) {
        await act(async () => { useMachineStore.setState({ sessionState: 'ready' }); });
        expect(heights()).toHaveLength(1);
        await act(async () => { useMachineStore.setState({ sessionState: 'disconnected' }); });
        expect(heights()).toHaveLength(0);
      }
      expect(errors.mock.calls.filter(([message]) => String(message).includes('same key'))).toEqual([]);
    } finally {
      errors.mockRestore();
      platform.mockRestore();
    }
  });
});

describe('Devices dialog: review fixes', () => {
  it('names the active tab once, on the tab, and labels the tab panel by it', async () => {
    setStore(makeProfile());
    await renderDialog();
    const panel = screen.getByRole('tabpanel', { name: 'Connection' });
    expect(panel).toBe(screen.getByTestId('device-settings-scroll-region'));
    // The only other "Connection" text in the panel is the Laser connection field's own label.
    const repeats = (word: string) =>
      within(panel).queryAllByText(word).filter((el) => !el.id.endsWith('-label'));
    expect(repeats('Connection')).toEqual([]);
    await act(async () => { fireEvent.click(screen.getByTestId('tab-machine')); });
    expect(screen.getByRole('tabpanel', { name: 'Machine' })).toBe(panel);
    expect(repeats('Machine')).toEqual([]);
  });

  it('puts the BSL Disconnect on one row with the state, state left, and not full width', async () => {
    const bsl = makeProfile({ id: 'bsl-1', name: 'Galvo laser', firmware_type: 'bsl' });
    setStore(bsl, { sessionState: 'ready' });
    await renderDialog();
    const disconnect = button('Disconnect');
    expect(disconnect.className.split(/\s+/)).not.toContain('w-full');
    const state = screen.getByText('Ready');
    const row = disconnect.parentElement as HTMLElement;
    expect(row).toBe(state.parentElement);
    expect(row.className.split(/\s+/)).toEqual(expect.arrayContaining(['flex', 'items-center', 'justify-between']));
    expect(row.firstElementChild).toBe(state);
    expect(row.lastElementChild).toBe(disconnect);
  });
});

describe('Devices dialog: review fixes, GRBL connection row', () => {
  afterEach(async () => {
    await act(async () => { await i18n.changeLanguage(DEFAULT_LOCALE); });
  });

  const connectionRow = (buttonName: string) => {
    const control = button(buttonName);
    const row = control.parentElement as HTMLElement;
    const dot = screen.getByTestId('device-settings-connection-dot');
    expect(control.className.split(/\s+/)).not.toContain('w-full');
    expect(row.className.split(/\s+/)).toEqual(
      expect.arrayContaining(['flex', 'flex-wrap', 'items-center', 'justify-between', 'gap-2']),
    );
    // State (dot and label) left, button right, in one row.
    expect(row.contains(dot)).toBe(true);
    expect(row.firstElementChild?.contains(dot)).toBe(true);
    expect(row.lastElementChild).toBe(control);
    return { control, row };
  };

  it('puts the GRBL Disconnect on one row with the connection state', async () => {
    setStore(makeProfile(), { sessionState: 'ready', connectedPort: '/dev/ttyUSB0' });
    await renderDialog();
    const { control, row } = connectionRow('Disconnect');
    expect(row.firstElementChild?.textContent).toBe('Ready');
    expect(control).toBeEnabled();
  });

  it('uses the same row for Connect, so the button does not move when the state changes', async () => {
    setStore(makeProfile());
    await renderDialog();
    const { row } = connectionRow('Connect');
    expect(row.firstElementChild?.textContent).toBe('Disconnected');
    act(() => useMachineStore.setState({ sessionState: 'ready', connectedPort: '/dev/ttyUSB0' }));
    expect(connectionRow('Disconnect').row).toBe(row);
  });

  it('keeps both the state and the button in German, on a row that may wrap', async () => {
    await act(async () => { await i18n.changeLanguage('de'); });
    setStore(makeProfile(), { sessionState: 'ready', connectedPort: '/dev/ttyUSB0' });
    await renderDialog();
    const { row } = connectionRow('Trennen');
    expect(row.firstElementChild?.textContent).toBe('Bereit');
  });
});

describe('Devices dialog parity: Machine tab', () => {
  it('shows the empty state without an active profile', async () => {
    setStore(null);
    await renderDialog('machine');
    expect(screen.getByTestId('machine-tab')).toHaveTextContent('No active profile selected');
  });

  it('keeps every field of a GRBL profile', async () => {
    setStore(makeProfile());
    await renderDialog('machine');
    expect(screen.getByTestId('machine-tab')).toBeInTheDocument();
    for (const name of ['Bed Width (mm)', 'Bed Height (mm)', 'Max Speed (mm/min)', 'Max Power (%)',
      'Fire Power (%)', 'Tab Pulse Width (ms)', 'S-value Max', 'Dot Width (mm)']) {
      expect(spin(name)).toBeInTheDocument();
    }
    expect(combobox(/^Speed Time Unit/)).toBeInTheDocument();
    expect(combobox('Origin')).toBeInTheDocument();
    expect(checkbox('Home on connect')).toBeInTheDocument();
    expect(screen.getByText(/moves to the endstops after connecting/)).toBeInTheDocument();
    expect(screen.getByText(/does not configure switches/)).toBeInTheDocument();
    for (const text of ['Homing', 'Job Checklist', 'Frame Continuously', 'Laser-On Framing',
      'Enable Fire button', 'CNC Machine', 'Constant Power (M3)', 'Emit S on Every G1',
      'Use G0 for Overscan', 'Enable Scanning Offset']) {
      expect(screen.getByText(text)).toBeInTheDocument();
    }
    // Camera metadata.
    expect(screen.getByLabelText('Selected Camera')).toBeInTheDocument();
    expect(screen.getByText('Alignment')).toBeInTheDocument();
    expect(screen.getAllByText('None').length).toBeGreaterThanOrEqual(2);
    // Calibration.
    expect(checkbox('Enable Dot Width Correction')).toBeChecked();
    const table = screen.getByTestId('scanning-offset-table');
    expect(within(table).getAllByRole('spinbutton')).toHaveLength(2);
    expect(within(table).getByRole('button', { name: 'Add Entry' })).toBeInTheDocument();
    // Rotary, off.
    expect(within(screen.getByTestId('rotary-settings')).getByRole('checkbox', { name: 'Enable Rotary Mode' })).not.toBeChecked();
    expect(screen.getByTestId('machine-save-btn')).toHaveAccessibleName('Save');
    expect(screen.queryByTestId('galvo-source-limits')).toBeNull();
  });

  it('names every Machine tab checkbox', async () => {
    setStore(makeProfile());
    await renderDialog('machine');
    for (const name of ['Homing', 'Job Checklist', 'Frame Continuously', 'Laser-On Framing',
      'Enable Fire button', 'CNC Machine', 'Constant Power (M3)', 'Emit S on Every G1',
      'Use G0 for Overscan', 'Enable Scanning Offset']) {
      expect(checkbox(name)).toBeInTheDocument();
    }
    expect(checkbox('Homing')).toBeChecked();
    expect(checkbox('Use G0 for Overscan')).toBeChecked();
    expect(checkbox('Enable Scanning Offset')).toBeChecked();
  });

  it('names the scanning offset Remove entry button', async () => {
    setStore(makeProfile());
    await renderDialog('machine');
    const table = screen.getByTestId('scanning-offset-table');
    fireEvent.click(within(table).getByRole('button', { name: 'Remove entry' }));
    expect(within(table).queryByRole('button', { name: 'Remove entry' })).toBeNull();
  });

  it('keeps the camera metadata Clear buttons when data is saved', async () => {
    setStore(makeProfile({ camera_calibration: {} as never, camera_alignment: {} as never }));
    await renderDialog('machine');
    expect(screen.getAllByRole('button', { name: 'Clear' })).toHaveLength(2);
    expect(screen.getAllByText('Saved').length).toBeGreaterThanOrEqual(2);
  });

  it('keeps every rotary field when rotary is enabled', async () => {
    setStore(makeProfile({ rotary_enabled: true, rotary_axis: 'z' }));
    await renderDialog('machine');
    const rotary = screen.getByTestId('rotary-settings');
    expect(rotary).toHaveTextContent(/Rotary Attachment/i);
    expect(rotary).toHaveTextContent('Use Start From Current Position');
    expect(within(rotary).getByRole('combobox', { name: 'Rotary Type' })).toBeInTheDocument();
    expect(within(rotary).getByRole('combobox', { name: 'Rotary Axis' })).toBeInTheDocument();
    for (const name of ['Travel per Rotation (mm)', 'Driven Roller Diameter (mm)', 'Object Diameter (mm)']) {
      expect(within(rotary).getByRole('spinbutton', { name })).toBeInTheDocument();
    }
    expect(rotary).toHaveTextContent('Surface circumference:');
    expect(within(rotary).getByRole('checkbox', { name: 'Reverse Rotary Direction' })).toBeInTheDocument();
    expect(rotary).toHaveTextContent('Z-axis rotary mode disables job Z offsets');
  });

  it('keeps the galvo source limits and hides gantry-only fields for a galvo profile', async () => {
    setStore(galvoProfile);
    await renderDialog('machine');
    const limits = screen.getByTestId('galvo-source-limits');
    expect(limits).toHaveTextContent(/Laser source limits/i);
    expect(limits).toHaveTextContent('Enter the limits from your laser source');
    for (const name of ['Maximum power (%)', 'Minimum frequency (kHz)', 'Maximum frequency (kHz)', 'Default frequency (kHz)']) {
      expect(within(limits).getByRole('spinbutton', { name })).toBeInTheDocument();
    }
    expect(within(limits).getByRole('checkbox', { name: 'MOPA source with adjustable pulse width' })).toBeInTheDocument();
    expect(within(limits).getByRole('button', { name: 'Save source limits' })).toBeEnabled();
    expect(screen.queryByTestId('rotary-settings')).toBeNull();
    expect(screen.queryByText('Homing')).toBeNull();
    expect(screen.queryByTestId('scanning-offset-table')).toBeNull();
    expect(checkbox('Enable Dot Width Correction')).toBeInTheDocument();
  });
});

describe('Devices dialog parity: GRBL and Controller tabs', () => {
  it('keeps the apply box, grouped setting rows, and staged Write/Revert controls', async () => {
    setStore(makeProfile());
    await renderDialog('grbl');
    expect(await screen.findByText('$30')).toBeInTheDocument();
    expect(screen.getByTestId('grbl-tab')).toHaveTextContent('Apply live GRBL values to the active profile');
    expect(button('Apply to Active Profile')).toBeEnabled();
    const rateInput = screen.getByDisplayValue('6000');
    fireEvent.change(rateInput, { target: { value: '5000' } });
    expect(screen.getByTestId('grbl-staged-diff')).toBeInTheDocument();
    expect(screen.getByTestId('grbl-write-btn')).toBeInTheDocument();
    expect(screen.getByTestId('grbl-revert-btn')).toBeInTheDocument();
  });

  it('marks each GRBL setting row with grbl-setting-row and its key', async () => {
    setStore(makeProfile());
    await renderDialog('grbl');
    await screen.findByText('$30');
    const rows = screen.getAllByTestId('grbl-setting-row');
    expect(rows.map((row) => row.dataset.key)).toEqual(['$30', '$110']);
    expect(within(rows[1]).getByDisplayValue('6000')).toBeInTheDocument();
  });

  it('keeps the controller info rows', async () => {
    setStore(makeProfile());
    await renderDialog('controller');
    expect(await screen.findByText('GRBL 1.1h')).toBeInTheDocument();
    expect(screen.getByTestId('controller-tab')).toHaveTextContent('Firmware');
  });
});

describe('Devices dialog parity: Discovery tab', () => {
  it('keeps the header actions, counts and empty state', async () => {
    setStore(makeProfile(), {
      discoveryState: {
        phase: 'scanning', status_text: 'Scanning...', candidates: [],
        scanned_serial_count: 2, scanned_tcp_count: 1, scanned_usb_count: 0, started_at: null, completed_at: null,
      },
    });
    await renderDialog('discovery');
    const tab = screen.getByTestId('discovery-tab');
    expect(tab).toHaveTextContent(/Device Discovery/i);
    expect(tab).toHaveTextContent('Scanning...');
    expect(button('Refresh')).toBeInTheDocument();
    expect(button('Scan')).toBeInTheDocument();
    expect(button('Cancel')).toBeInTheDocument();
    expect(tab).toHaveTextContent('Serial 2 / TCP 1 / USB 0');
    expect(tab).toHaveTextContent('No discovery candidates yet. Click Scan to search for devices.');
  });

  it('keeps each candidate row with its actions and unsupported reason', async () => {
    setStore(makeProfile(), {
      discoveryState: {
        phase: 'completed', status_text: 'Done', scanned_serial_count: 1, scanned_tcp_count: 0,
        scanned_usb_count: 0, started_at: null, completed_at: null,
        candidates: [
          candidate(),
          candidate({ id: 'cand-2', identity: { display_name: 'Odd Device' }, product_tier: 'unavailable', unsupported_reason: 'Not a laser' }),
        ],
      },
    });
    await renderDialog('discovery');
    expect(screen.getByText('USB Serial Device')).toBeInTheDocument();
    expect(screen.getAllByText('GRBL 1.1h detected')).toHaveLength(2);
    expect(screen.getAllByText('90%').length).toBe(2);
    expect(screen.getAllByRole('button', { name: 'Bootstrap Profile' })).toHaveLength(2);
    const connects = screen.getAllByRole('button', { name: 'Connect' });
    expect(connects).toHaveLength(2);
    expect(connects[0]).toBeEnabled();
    expect(connects[1]).toBeDisabled();
    expect(connects[1]).toHaveAccessibleDescription('Not a laser');
    expect(screen.getByText('Not a laser')).toBeVisible();
  });

  it('marks each candidate row with discovery-candidate', async () => {
    setStore(makeProfile(), {
      discoveryState: {
        phase: 'completed', status_text: 'Done', scanned_serial_count: 1, scanned_tcp_count: 0,
        scanned_usb_count: 0, started_at: null, completed_at: null,
        candidates: [
          candidate(),
          candidate({ id: 'cand-2', identity: { display_name: 'Odd Device' }, product_tier: 'unavailable', unsupported_reason: 'Not a laser' }),
        ],
      },
    });
    await renderDialog('discovery');
    const rows = screen.getAllByTestId('discovery-candidate');
    expect(rows).toHaveLength(2);
    expect(within(rows[0]).getByRole('button', { name: 'Connect' })).toBeEnabled();
    const odd = within(rows[1]).getByRole('button', { name: 'Connect' });
    expect(odd).toBeDisabled();
    expect(odd).not.toHaveAttribute('title');
    expect(within(rows[1]).getByText('Not a laser')).toBeInTheDocument();
  });
});

describe('Devices dialog parity: Profiles tab', () => {
  it('keeps the list, the list actions, the form, the preset panel and the row actions', async () => {
    setStore(makeProfile(), { activeProfileId: null });
    await renderDialog('profiles');
    const tab = screen.getByTestId('profiles-tab');
    expect(tab).toHaveTextContent('Select a profile to edit');
    for (const name of ['New', 'Set up galvo laser', 'Import']) expect(button(name)).toBeInTheDocument();
    expect(button('Export')).toBeDisabled();

    await act(async () => { fireEvent.click(screen.getByText('Test Machine')); });
    expect(screen.getByLabelText('Name')).toHaveValue('Test Machine');
    for (const name of ['Width (mm)', 'Height (mm)', 'Max Speed (mm/min)', 'Max Power %', 'Fire Power (%)',
      'S-value Max', 'Air Delay (ms)', 'Dot Width (mm)']) {
      expect(spin(name)).toBeInTheDocument();
    }
    for (const name of ['Baud Rate', 'Origin', 'Air Command', 'Streaming']) expect(combobox(name)).toBeInTheDocument();
    expect(combobox(/^Speed Time Unit/)).toBeInTheDocument();
    for (const label of ['Firmware', 'Notes', 'Selected Camera', 'Air On G-code', 'Air Off G-code', 'Start G-code', 'End G-code']) {
      expect(screen.getByLabelText(label)).toBeInTheDocument();
    }
    expect(screen.getByText(/Add one or more lines of G-code/)).toBeInTheDocument();
    expect(checkbox('Home on connect')).toBeInTheDocument();
    expect(checkbox('Enable Dot Width Correction')).toBeInTheDocument();
    expect(screen.getByTestId('scanning-offset-table')).toBeInTheDocument();
    for (const text of ['Homing', 'Constant Power (M3)', 'Laser-On Framing', 'Enable Fire button',
      'Emit S on Every G1', 'Use G0 for Overscan', 'Enable Scanning Offset']) {
      expect(screen.getByText(text)).toBeInTheDocument();
    }

    const preset = screen.getByTestId('machine-preset-panel');
    expect(preset).toHaveTextContent(/Machine Preset/i);
    await waitFor(() => expect(preset).toHaveTextContent('Preset A description'));
    expect(screen.getByTestId('machine-preset-select')).toBeInTheDocument();
    expect(screen.getByTestId('machine-preset-preview')).toHaveAccessibleName('Preview');
    expect(screen.getByTestId('machine-preset-apply')).toHaveAccessibleName('Apply');
    expect(button('Request a machine preset')).toBeInTheDocument();
    expect(button('Share machine test results')).toBeDisabled();

    expect(button('Save')).toBeInTheDocument();
    expect(button('Delete')).toBeEnabled();
    expect(button('Set Active')).toBeEnabled();
    expect(button('Export')).toBeEnabled();
  });

  it('heads the preset panel with one section heading like the sections after it', async () => {
    setStore(makeProfile());
    await renderDialog('profiles');
    await act(async () => { fireEvent.click(screen.getByText('Test Machine')); });
    const section = screen.getByTestId('machine-preset-section');
    expect(section.tagName).toBe('SECTION');
    const visible = within(section).getAllByText('Machine preset').filter((el) => !el.classList.contains('sr-only'));
    expect(visible).toHaveLength(1);
    expect(within(section).getByTestId('machine-preset-panel')).not.toHaveClass('border-t');
    expect(within(section).getByRole('combobox', { name: 'Machine preset' })).toBe(screen.getByTestId('machine-preset-select'));
  });

  it('keeps the synchronous warning and the discard prompt', async () => {
    setStore(makeProfile({ transfer_mode: 'synchronous' }));
    await renderDialog('profiles');
    await act(async () => { fireEvent.click(screen.getByText('Test Machine')); });
    expect(screen.getByText(/Synchronous streaming is much slower/)).toBeInTheDocument();
    expect(button('Delete')).toBeDisabled();
    expect(button('Set Active')).toBeDisabled();
    fireEvent.change(screen.getByLabelText('Notes'), { target: { value: 'edited' } });
    fireEvent.click(button('New'));
    expect(screen.getByText('Discard unsaved machine profile changes?')).toBeInTheDocument();
    expect(button('Keep Editing')).toBeInTheDocument();
    expect(button('Discard')).toBeInTheDocument();
  });

  it('opens the galvo laser setup, named, from the ACMER PM preset', async () => {
    setStore(makeProfile());
    await renderDialog('profiles');
    await act(async () => { fireEvent.click(screen.getByText('Test Machine')); });
    const picker = screen.getByTestId('machine-preset-select');
    await waitFor(() => expect(picker).not.toBeDisabled());
    fireEvent.click(picker);
    fireEvent.click(screen.getByRole('option', { name: 'ACMER PM' }));
    await act(async () => { fireEvent.click(within(screen.getByTestId('machine-preset-panel')).getByRole('button', { name: 'Set up this laser' })); });
    const setup = await screen.findByTestId('bsl-setup');
    expect(await within(setup).findByRole('textbox', { name: 'Name' })).toHaveValue('ACMER PM');
    expect(within(setup).getByText(/only been tested on a real Gweike G3/)).toBeInTheDocument();
    // Opened again from the profile list, it is a plain setup with no preset name.
    fireEvent.click(within(setup).getByRole('button', { name: 'Cancel' }));
    await act(async () => { fireEvent.click(button('Set up galvo laser')); });
    expect(await within(await screen.findByTestId('bsl-setup')).findByRole('textbox', { name: 'Name' })).toHaveValue('Galvo laser');
  });

  it('keeps a galvo setup card that is still reading when a preset asks for setup, and shows it', async () => {
    const base = mockInvoke.getMockImplementation()!;
    // The first card is still looking, as it is while it reads the laser over USB.
    mockInvoke.mockImplementation(async (cmd: string, args?: unknown) =>
      cmd === 'discover_bsl_setup' ? new Promise(() => {}) : base(cmd, args));
    const scrolled: Element[] = [];
    Object.defineProperty(HTMLElement.prototype, 'scrollIntoView', {
      configurable: true, value(this: HTMLElement) { scrolled.push(this); },
    });
    try {
      setStore(makeProfile());
      await renderDialog('profiles');
      await act(async () => { fireEvent.click(button('Set up galvo laser')); });
      const setup = await screen.findByTestId('bsl-setup');
      await act(async () => { fireEvent.click(screen.getByText('Test Machine')); });
      const picker = screen.getByTestId('machine-preset-select');
      await waitFor(() => expect(picker).not.toBeDisabled());
      fireEvent.click(picker);
      fireEvent.click(screen.getByRole('option', { name: 'ACMER PM' }));
      scrolled.length = 0;
      await act(async () => { fireEvent.click(within(screen.getByTestId('machine-preset-panel')).getByRole('button', { name: 'Set up this laser' })); });
      // The same card, not a new one that would find the laser busy.
      expect(screen.getByTestId('bsl-setup')).toBe(setup);
      expect(mockInvoke.mock.calls.filter(([cmd]) => cmd === 'discover_bsl_setup')).toHaveLength(1);
      expect(scrolled.some((element) => element.contains(setup))).toBe(true);
    } finally {
      delete (HTMLElement.prototype as { scrollIntoView?: unknown }).scrollIntoView;
    }
  });

  it('keeps the galvo setup card', async () => {
    setStore(makeProfile());
    await renderDialog('profiles');
    await act(async () => { fireEvent.click(button('Set up galvo laser')); });
    const setup = await screen.findByTestId('bsl-setup');
    expect(within(setup).getByRole('heading', { name: 'Set up galvo laser' })).toBeInTheDocument();
    expect(await within(setup).findByRole('button', { name: 'Add laser (status only)' })).toBeInTheDocument();
    expect(within(setup).getByRole('textbox', { name: 'Name' })).toHaveValue('Galvo laser');
    // No question about which laser it is: setup works that out itself.
    expect(within(setup).queryByRole('checkbox')).toBeNull();
    expect(within(setup).getByRole('button', { name: 'Cancel' })).toBeInTheDocument();
  });

  it('lists profiles as buttons and marks the one being edited', async () => {
    const second = makeProfile({ id: 'prof-2', name: 'Second Machine' });
    setStore(makeProfile());
    act(() => useMachineStore.setState({ profiles: [makeProfile(), second] }));
    await renderDialog('profiles');
    const first = button(/^Test Machine/);
    expect(first).toHaveTextContent('Test Machine(active)');
    expect(first).not.toHaveAttribute('aria-current');
    await act(async () => { fireEvent.click(first); });
    expect(first).toHaveAttribute('aria-current', 'true');
    expect(button('Second Machine')).not.toHaveAttribute('aria-current');
  });
});
