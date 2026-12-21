import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { DeviceFileImportReview } from '../DeviceFileImportReview';
import { MachineProfileDialog } from '../MachineProfileDialog';
import { useMachineStore } from '../../../stores/machineStore';
import { useNotificationStore } from '../../../stores/notificationStore';
import type { DeviceFileImportReport, MachineProfile } from '../../../types/machine';

const mockInvoke = vi.fn().mockResolvedValue([]);
const mockOpen = vi.fn().mockResolvedValue(null);
const mockSave = vi.fn().mockResolvedValue(null);

vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => mockInvoke(...args) }));
vi.mock('@tauri-apps/plugin-dialog', () => ({
  open: (...args: unknown[]) => mockOpen(...args),
  save: (...args: unknown[]) => mockSave(...args),
}));

const initialMachineState = useMachineStore.getState();
const initialNotificationState = useNotificationStore.getState();

function makeProfile(overrides: Partial<MachineProfile> = {}): MachineProfile {
  return {
    id: 'prof-1',
    name: 'Imported GRBL',
    bed_width_mm: 400,
    bed_height_mm: 400,
    max_speed_mm_min: 6000,
    max_power_percent: 100,
    s_value_max: 1000,
    homing_enabled: true,
    default_baud_rate: 115200,
    firmware_type: 'grbl',
    notes: '',
    origin: 'bottom_left',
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
    ...overrides,
  };
}

function makeReport(): DeviceFileImportReport {
  return {
    format: 'lbvendor',
    vendor: {
      vendor_name: 'Acme Lasers',
      vendor_url: 'https://example.com',
      support_url: 'https://support.example.com',
    },
    warnings: ['Ignored settings.lbprefs (application preferences are not imported).'],
    devices: [
      {
        source_file: 'devices/grbl.lbdev',
        display_name: 'Acme GRBL 20W',
        source_controller: 'GRBL',
        controller_family: 'grbl',
        firmware_type: 'grbl',
        support_status: 'supported',
        importable: true,
        found: ['Controller: GRBL (grbl)', 'Bed size: 400 x 400 mm', 'Baud rate: 115200'],
        warnings: [
          "Ignored saved port 'COM4' — select your active port when connecting.",
          'Redacted 1 macro(s) containing Wi-Fi or password credentials.',
        ],
        redacted_macro_count: 1,
        profile: makeProfile({ id: 'dev-1', name: 'Acme GRBL 20W', firmware_type: 'grbl' }),
      },
      {
        source_file: 'devices/ruida.lbdev',
        display_name: 'Acme CO2 60W',
        source_controller: 'Ruida',
        controller_family: 'ruida',
        firmware_type: 'ruida',
        support_status: 'experimental',
        importable: true,
        found: ['Controller: Ruida (ruida)', 'Bed size: 700 x 500 mm'],
        warnings: [
          "Beam Bench's Ruida adapter is Experimental. Verify all settings carefully before running live jobs.",
        ],
        redacted_macro_count: 0,
        profile: makeProfile({
          id: 'dev-2',
          name: 'Acme CO2 60W',
          firmware_type: 'ruida',
          bed_width_mm: 700,
          bed_height_mm: 500,
        }),
      },
      {
        source_file: 'devices/tw.lbdev',
        display_name: 'Legacy TopWisdom',
        source_controller: 'TopWisdom',
        controller_family: 'unsupported',
        firmware_type: 'topwisdom',
        support_status: 'unsupported',
        importable: false,
        found: ['Controller: TopWisdom (topwisdom)'],
        warnings: [
          "Controller 'TopWisdom' is not supported by Beam Bench and cannot be imported.",
        ],
        redacted_macro_count: 0,
        profile: null,
      },
    ],
  };
}

beforeEach(() => {
  mockInvoke.mockReset();
  mockInvoke.mockResolvedValue([]);
  mockOpen.mockReset();
  mockOpen.mockResolvedValue(null);
  mockSave.mockReset();
  mockSave.mockResolvedValue(null);
});

afterEach(() => {
  cleanup();
  useMachineStore.setState(initialMachineState, true);
  useNotificationStore.setState(initialNotificationState, true);
});

describe('DeviceFileImportReview', () => {
  it('renders mapped settings, warnings, vendor metadata, and filters selected profiles on import', () => {
    const report = makeReport();
    const onImport = vi.fn();
    const onCancel = vi.fn();

    render(
      <DeviceFileImportReview
        report={report}
        importing={false}
        error={null}
        onCancel={onCancel}
        onImport={onImport}
      />,
    );

    expect(screen.getByTestId('device-file-import-review')).toBeDefined();
    expect(screen.getByText('2 importable; 1 unsupported')).toBeDefined();
    expect(screen.getByTestId('device-file-vendor-info').textContent).toContain('Acme Lasers');
    expect(screen.getByTestId('device-file-archive-warnings').textContent).toContain(
      'settings.lbprefs',
    );
    expect(screen.getByText(/Redacted 1 macro/)).toBeDefined();
    expect(screen.getByText(/Ignored saved port 'COM4'/)).toBeDefined();

    const grblCheckbox = screen.getByLabelText('Select Acme GRBL 20W') as HTMLInputElement;
    const ruidaCheckbox = screen.getByLabelText('Select Acme CO2 60W') as HTMLInputElement;
    const twCheckbox = screen.getByLabelText('Select Legacy TopWisdom') as HTMLInputElement;

    expect(grblCheckbox.checked).toBe(true);
    expect(ruidaCheckbox.checked).toBe(true);
    expect(twCheckbox.checked).toBe(false);
    expect(twCheckbox.disabled).toBe(true);

    // Uncheck the Ruida device so only GRBL is submitted.
    fireEvent.click(ruidaCheckbox);
    expect(ruidaCheckbox.checked).toBe(false);

    fireEvent.click(screen.getByTestId('device-file-import-confirm'));
    expect(onImport).toHaveBeenCalledTimes(1);
    expect(onImport).toHaveBeenCalledWith([report.devices[0].profile]);
  });

  it('disables confirm when no importable devices are selected', () => {
    const report = makeReport();
    render(
      <DeviceFileImportReview
        report={report}
        importing={false}
        error={null}
        onCancel={vi.fn()}
        onImport={vi.fn()}
      />,
    );

    fireEvent.click(screen.getByLabelText('Select Acme GRBL 20W'));
    fireEvent.click(screen.getByLabelText('Select Acme CO2 60W'));
    expect((screen.getByTestId('device-file-import-confirm') as HTMLButtonElement).disabled).toBe(
      true,
    );
  });

  it('integrates preview and reviewed import inside MachineProfileDialog', async () => {
    const report = makeReport();
    const savedProfile = makeProfile({ id: 'saved-99', name: 'Acme GRBL 20W' });
    const loadProfiles = vi.fn().mockResolvedValue(undefined);
    const setActiveProfile = vi.fn().mockResolvedValue(undefined);

    useMachineStore.setState({
      profiles: [],
      activeProfileId: null,
      loadProfiles,
      saveProfile: vi.fn().mockResolvedValue(undefined),
      deleteProfile: vi.fn().mockResolvedValue(undefined),
      setActiveProfile,
    });

    mockOpen.mockResolvedValue('/tmp/vendor-pack.lbvendor');
    mockInvoke.mockImplementation((command: string) => {
      if (command === 'preview_device_file_import') return Promise.resolve(report);
      if (command === 'apply_device_file_import') return Promise.resolve([savedProfile]);
      return Promise.resolve([]);
    });

    render(<MachineProfileDialog onClose={vi.fn()} />);

    fireEvent.click(screen.getByTestId('import-device-file-button'));

    await waitFor(() => {
      expect(mockOpen).toHaveBeenCalledWith(
        expect.objectContaining({
          filters: [
            expect.objectContaining({
              extensions: ['lbdev', 'lbzip', 'lbvendor'],
            }),
          ],
        }),
      );
      expect(mockInvoke).toHaveBeenCalledWith('preview_device_file_import', {
        path: '/tmp/vendor-pack.lbvendor',
      });
      expect(screen.getByTestId('device-file-import-review')).toBeDefined();
    });

    // Uncheck the second device and confirm import.
    fireEvent.click(screen.getByLabelText('Select Acme CO2 60W'));
    fireEvent.click(screen.getByTestId('device-file-import-confirm'));

    await waitFor(() => {
      expect(mockInvoke).toHaveBeenCalledWith('apply_device_file_import', {
        profiles: [report.devices[0].profile],
      });
      expect(screen.queryByTestId('device-file-import-review')).toBeNull();
    });

    expect(loadProfiles).toHaveBeenCalledTimes(2);
    expect(setActiveProfile).not.toHaveBeenCalled();
  });
});
