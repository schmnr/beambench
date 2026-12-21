import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { useMachineStore } from '../../../stores/machineStore';
import { useNotificationStore } from '../../../stores/notificationStore';
import { machineService } from '../../../services/machineService';
import type {
  ControllerConnectionResult,
  GalvoConnectionOptions,
  JczUsbDeviceInfo,
} from '../../../types/machine';
import { EMPTY_GALVO_CONNECTION_OPTIONS, GalvoConnectionSetup } from '../GalvoConnectionSetup';
import { GalvoFirstUseWarning } from '../GalvoFirstUseWarning';
import { chooseOption, selectedOptionLabel } from '../../../test-utils/selectHelpers';

vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn() }));

vi.mock('../../../services/machineService', () => ({
  machineService: {
    beginUsbControllerConnection: vi.fn(),
    getMachineStatus: vi.fn(),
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
  mocked.getMachineProfiles.mockResolvedValue([]);
});

afterEach(() => {
  cleanup();
  useMachineStore.setState(initialMachineState, true);
  useNotificationStore.setState({ notifications: [] });
});

describe('galvo experimental notice', () => {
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
    const notice = screen.getByTestId('galvo-first-use-warning').textContent ?? '';
    expect(notice).toContain("We don't own every machine");
    expect(notice).toContain('at your own risk');
    // One plain notice: no dry run and no power limit are mentioned any more.
    expect(notice).not.toMatch(/dry run|frame once|30%|limited/i);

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

describe('galvo connection setup', () => {
  it('never preselects a laser source', async () => {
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
    expect(selectedOptionLabel('Laser source')).toBe('Choose the laser source');
    await chooseOption('Laser source', 'CO2');
    expect(onChange).toHaveBeenCalledWith(expect.objectContaining({ source_kind: 'co2' }));
    await chooseOption('Laser source', 'UV');
    expect(onChange).toHaveBeenCalledWith(expect.objectContaining({ source_kind: 'uv' }));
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
});
