import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { useMachineStore } from '../../../stores/machineStore';
import { useNotificationStore } from '../../../stores/notificationStore';
import { machineService } from '../../../services/machineService';
import type {
  ControllerConnectionResult,
  GalvoConnectionOptions,
  GalvoFirstUseStatus,
  JczUsbDeviceInfo,
} from '../../../types/machine';
import { EMPTY_GALVO_CONNECTION_OPTIONS, GalvoConnectionSetup } from '../GalvoConnectionSetup';
import { GalvoFirstUseChecks } from '../GalvoFirstUseChecks';
import { GalvoFirstUseWarning } from '../GalvoFirstUseWarning';

vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn() }));

vi.mock('../../../services/machineService', () => ({
  machineService: {
    beginUsbControllerConnection: vi.fn(),
    getMachineStatus: vi.fn(),
    getGalvoFirstUseStatus: vi.fn(),
    resetGalvoFirstUseChecks: vi.fn(),
    getRuntimeState: vi.fn(),
    getMachineProfiles: vi.fn(),
    getActiveProfileId: vi.fn(),
  },
}));

const mocked = vi.mocked(machineService);
const initialMachineState = useMachineStore.getState();

const device: JczUsbDeviceInfo = {
  bus_id: '20',
  device_address: 7,
  port_numbers: [1, 3],
  vendor_id: 0x9588,
  product_id: 0x9899,
  manufacturer: 'BJJCZ',
  product: 'USBLMCV4',
  needs_firmware: false,
  driver: null,
  windows_driver_compatible: null,
};

const fiber: GalvoConnectionOptions = { ...EMPTY_GALVO_CONNECTION_OPTIONS, source_kind: 'fiber' };

function status(overrides: Partial<GalvoFirstUseStatus> = {}): GalvoFirstUseStatus {
  return {
    board_connected: true,
    acknowledged: true,
    pointer_frame_completed: false,
    stop_pressed_during_frame: false,
    first_mark_completed: false,
    dry_run_complete: false,
    power_cap_percent: 30,
    board_key_source: 'board_serial',
    remembered_boards: 1,
    ...overrides,
  };
}

const connected: ControllerConnectionResult = {
  status: 'connected',
  session_state: 'ready',
  endpoint: { type: 'usb', device_id: 'usb-bus-20-ports-1.3', vendor_id: 0x9588, product_id: 0x9899 },
  choice: {
    selection: { mode: 'known_driver', driver: 'jcz_galvo' },
    driver: 'jcz_galvo',
    source: 'known_driver_selection',
    detected_identity: null,
    requires_experimental_mode: true,
    mismatch: false,
    override_scope: null,
    requires_experimental_compatibility_handshake: false,
  },
} as ControllerConnectionResult;

beforeEach(() => {
  vi.clearAllMocks();
  mocked.getMachineStatus.mockRejectedValue(new Error('not needed'));
  mocked.getGalvoFirstUseStatus.mockResolvedValue(status());
  mocked.getMachineProfiles.mockResolvedValue([]);
});

afterEach(() => {
  cleanup();
  useMachineStore.setState(initialMachineState, true);
  useNotificationStore.setState({ notifications: [] });
});

describe('galvo first-use warning', () => {
  it('asks once instead of failing when the board has not been accepted yet', async () => {
    mocked.beginUsbControllerConnection.mockRejectedValueOnce(
      '[galvo_first_use_acknowledgement_required] Read and accept the first-use warning.',
    );
    await useMachineStore.getState().connectJczGalvo(device, fiber);

    // Refused quietly: a prompt, no error, and nothing was acknowledged for the user.
    expect(mocked.beginUsbControllerConnection).toHaveBeenCalledWith(
      device,
      { mode: 'known_driver', driver: 'jcz_galvo' },
      expect.objectContaining({ source_kind: 'fiber', first_use_acknowledged: false }),
    );
    expect(useMachineStore.getState().galvoFirstUsePrompt).toEqual({ device, options: fiber });
    expect(useMachineStore.getState().error).toBeNull();
    expect(useNotificationStore.getState().notifications).toHaveLength(0);

    render(<GalvoFirstUseWarning />);
    expect(screen.getByTestId('galvo-first-use-warning').textContent).toContain(
      'never been run on a physical machine',
    );
    expect(screen.getByTestId('galvo-first-use-warning').textContent).toContain('30%');

    mocked.beginUsbControllerConnection.mockResolvedValueOnce(connected);
    fireEvent.click(screen.getByTestId('galvo-first-use-accept'));
    await waitFor(() => expect(useMachineStore.getState().sessionState).toBe('ready'));
    expect(mocked.beginUsbControllerConnection).toHaveBeenLastCalledWith(
      device,
      { mode: 'known_driver', driver: 'jcz_galvo' },
      expect.objectContaining({ first_use_acknowledged: true }),
    );
    expect(useMachineStore.getState().galvoFirstUsePrompt).toBeNull();
  });

  it('leaves the board alone when the warning is cancelled', async () => {
    mocked.beginUsbControllerConnection.mockRejectedValueOnce(
      '[galvo_first_use_acknowledgement_required]',
    );
    await useMachineStore.getState().connectJczGalvo(device, fiber);
    render(<GalvoFirstUseWarning />);
    fireEvent.click(screen.getByText('Cancel'));
    expect(useMachineStore.getState().galvoFirstUsePrompt).toBeNull();
    expect(mocked.beginUsbControllerConnection).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId('galvo-first-use-warning')).toBeNull();
  });

  it('renders nothing when no board is waiting', () => {
    render(<GalvoFirstUseWarning />);
    expect(screen.queryByTestId('galvo-first-use-warning')).toBeNull();
  });
});

describe('galvo first-use checks', () => {
  it('shows what is still needed before Start unlocks', async () => {
    mocked.getGalvoFirstUseStatus.mockResolvedValue(status({ pointer_frame_completed: true }));
    render(<GalvoFirstUseChecks />);
    await waitFor(() => expect(screen.getByTestId('galvo-first-use-checks')).toBeTruthy());
    expect(screen.getByTestId('galvo-check-frame').dataset.done).toBe('true');
    expect(screen.getByTestId('galvo-check-stop').dataset.done).toBe('false');
    expect(screen.getByTestId('galvo-check-power-cap').textContent).toContain('30%');
  });

  it('keeps showing the power limit after the dry run and disappears when all is done', async () => {
    mocked.getGalvoFirstUseStatus.mockResolvedValue(
      status({
        pointer_frame_completed: true,
        stop_pressed_during_frame: true,
        dry_run_complete: true,
      }),
    );
    render(<GalvoFirstUseChecks />);
    await waitFor(() => expect(screen.getByTestId('galvo-check-power-cap')).toBeTruthy());
    expect(screen.queryByTestId('galvo-check-frame')).toBeNull();

    mocked.getGalvoFirstUseStatus.mockResolvedValue(
      status({
        pointer_frame_completed: true,
        stop_pressed_during_frame: true,
        dry_run_complete: true,
        first_mark_completed: true,
        power_cap_percent: null,
      }),
    );
    await act(async () => {
      await useMachineStore.getState().refreshGalvoFirstUseStatus();
    });
    await waitFor(() => expect(screen.queryByTestId('galvo-first-use-checks')).toBeNull());
  });

  it('shows nothing for a machine that is not a galvo board', async () => {
    mocked.getGalvoFirstUseStatus.mockResolvedValue(status({ board_connected: false }));
    render(<GalvoFirstUseChecks />);
    await waitFor(() => expect(mocked.getGalvoFirstUseStatus).toHaveBeenCalled());
    expect(screen.queryByTestId('galvo-first-use-checks')).toBeNull();
  });
});

describe('galvo connection setup', () => {
  it('never preselects a laser source', () => {
    const onChange = vi.fn();
    render(
      <GalvoConnectionSetup
        options={EMPTY_GALVO_CONNECTION_OPTIONS}
        onChange={onChange}
        fieldWidthMm={110}
        fieldHeightMm={110}
        needsFirmware={false}
      />,
    );
    const select = screen.getByLabelText('Laser source') as HTMLSelectElement;
    expect(select.value).toBe('');
    fireEvent.change(select, { target: { value: 'co2' } });
    expect(onChange).toHaveBeenCalledWith(expect.objectContaining({ source_kind: 'co2' }));
    expect(screen.getByTestId('galvo-connection-setup').textContent).toContain('110 x 110 mm');
    expect(screen.queryByTestId('galvo-needs-firmware')).toBeNull();
  });

  it('explains a board that is waiting for firmware', () => {
    render(
      <GalvoConnectionSetup
        options={fiber}
        onChange={vi.fn()}
        fieldWidthMm={110}
        fieldHeightMm={110}
        needsFirmware
      />,
    );
    expect(screen.getByTestId('galvo-needs-firmware').textContent).toContain(
      'does not load firmware',
    );
  });

  it('resets the first-use checks on request', async () => {
    mocked.resetGalvoFirstUseChecks.mockResolvedValue(
      status({ board_connected: false, acknowledged: false, remembered_boards: 0 }),
    );
    render(
      <GalvoConnectionSetup
        options={fiber}
        onChange={vi.fn()}
        fieldWidthMm={110}
        fieldHeightMm={110}
        needsFirmware={false}
      />,
    );
    fireEvent.click(screen.getByTestId('galvo-reset-first-use'));
    await waitFor(() => expect(mocked.resetGalvoFirstUseChecks).toHaveBeenCalledTimes(1));
    await waitFor(() =>
      expect(useMachineStore.getState().galvoFirstUseStatus?.remembered_boards).toBe(0),
    );
  });
});
