import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { useMachineStore } from '../../../stores/machineStore';
import { machineService } from '../../../services/machineService';
import type {
  GalvoConfigImportReport,
  GalvoConnectionOptions,
  MachineProfile,
} from '../../../types/machine';
import { EMPTY_GALVO_CONNECTION_OPTIONS, GalvoConnectionSetup } from '../GalvoConnectionSetup';
import { GalvoConfigImportReview } from '../GalvoConfigImportReview';

vi.mock('@tauri-apps/plugin-dialog', () => ({ open: vi.fn() }));

vi.mock('../../../services/machineService', () => ({
  machineService: {
    pickGalvoConfigFilePath: vi.fn(),
    importGalvoConfigFile: vi.fn(),
    applyGalvoConfigImport: vi.fn(),
  },
}));

const mocked = vi.mocked(machineService);
const initialMachineState = useMachineStore.getState();

const sampleReport: GalvoConfigImportReport = {
  format: 'ezcad_markcfg',
  file_name: 'markcfg7',
  config: {
    field_width_mm: 165,
    field_height_mm: 165,
    swap_xy: true,
    flip_x: false,
    flip_y: true,
    timing: {
      jump_speed_mm_min: 240_000,
      jump_delay_short_us: 120,
      jump_delay_long_us: 400,
      jump_delay_long_distance_mm: 10,
      laser_on_delay_us: -20,
      laser_off_delay_us: 180,
      mark_end_delay_us: 300,
      polygon_delay_us: 100,
    },
    source_kind: 'fiber',
    mopa_pulse_width_capable: true,
    frequency_khz_min: 1,
    frequency_khz_max: 4000,
    default_frequency_khz: 30,
    pointer_offset_x_mm: -1.25,
    pointer_offset_y_mm: 0.75,
    referenced_cor_file: 'jcz165.cor',
  },
  fields: [
    { field: 'field_size_mm', source_key: 'FIELDSIZE', display_value: '165 x 165 mm' },
  ],
  warnings: ['ENDTC was negative (-300 µs) and was clamped to 0 µs.'],
};

const activeProfile: MachineProfile = {
  id: 'profile-galvo-1',
  name: 'JCZ Fiber',
  bed_width_mm: 110,
  bed_height_mm: 110,
  max_speed_mm_min: 900_000,
  max_power_percent: 100,
  s_value_max: 1000,
  homing_enabled: false,
  default_baud_rate: 0,
  firmware_type: 'jcz',
  notes: '',
  origin: 'bottom_left',
  air_assist_enabled: false,
  air_assist_on_gcode: 'M7',
  air_assist_off_gcode: 'M9',
  z_axis_enabled: false,
  z_move_feed_mm_min: 300,
  enable_laser_fire_button: false,
  fire_power_percent: 1,
  rotary_enabled: false,
  rotary_type: 'roller',
  rotary_axis: 'y',
  rotary_mm_per_rotation: 50,
  rotary_roller_diameter_mm: 16,
  rotary_object_diameter_mm: 75,
  rotary_reverse: false,
  galvo: {
    field_width_mm: 110,
    field_height_mm: 110,
    swap_xy: false,
    flip_x: false,
    flip_y: false,
    pointer_offset_x_mm: 0,
    pointer_offset_y_mm: 0,
    sources: [],
    timing: {},
  },
} as unknown as MachineProfile;

beforeEach(() => {
  vi.clearAllMocks();
});

afterEach(() => {
  cleanup();
  useMachineStore.setState(initialMachineState, true);
});

describe('GalvoConfigImportReview', () => {
  it('renders imported fields, warnings, and referenced .cor filename', () => {
    const onCancel = vi.fn();
    const onConfirm = vi.fn();
    render(
      <GalvoConfigImportReview
        report={sampleReport}
        applying={false}
        error={null}
        onCancel={onCancel}
        onConfirm={onConfirm}
      />,
    );

    expect(screen.getByTestId('galvo-config-import-filename').textContent).toBe('markcfg7');
    const values = screen.getByTestId('galvo-config-import-values').textContent ?? '';
    expect(values).toContain('165 x 165 mm');
    expect(values).toContain('Fiber');
    expect(values).toContain('1 – 4,000 kHz');
    expect(values).toContain('4,000 mm/s');
    expect(values).toContain('-20 µs');
    expect(values).toContain('-1.25, 0.75 mm');

    const corNotice = screen.getByTestId('galvo-config-import-cor-notice').textContent ?? '';
    expect(corNotice).toContain('jcz165.cor');

    const warnings = screen.getByTestId('galvo-config-import-warnings').textContent ?? '';
    expect(warnings).toContain('ENDTC was negative');

    fireEvent.click(screen.getByTestId('galvo-config-import-confirm'));
    expect(onConfirm).toHaveBeenCalledTimes(1);
  });
});

describe('GalvoConnectionSetup config import flow', () => {
  it('opens review, applies confirmed settings to active profile, and surfaces referenced .cor hint', async () => {
    useMachineStore.setState({
      profiles: [activeProfile],
      activeProfileId: activeProfile.id,
    });
    const updatedProfile: MachineProfile = {
      ...activeProfile,
      bed_width_mm: 165,
      bed_height_mm: 165,
      galvo: {
        ...activeProfile.galvo!,
        field_width_mm: 165,
        field_height_mm: 165,
        swap_xy: true,
        flip_x: false,
        flip_y: true,
      },
    };
    mocked.pickGalvoConfigFilePath.mockResolvedValueOnce('/tmp/markcfg7');
    mocked.importGalvoConfigFile.mockResolvedValueOnce(sampleReport);
    mocked.applyGalvoConfigImport.mockResolvedValueOnce(updatedProfile);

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

    fireEvent.click(screen.getByTestId('galvo-import-config'));
    await waitFor(() => expect(screen.getByTestId('galvo-config-import-review')).toBeTruthy());

    fireEvent.click(screen.getByTestId('galvo-config-import-confirm'));
    await waitFor(() => expect(screen.queryByTestId('galvo-config-import-review')).toBeNull());

    expect(mocked.applyGalvoConfigImport).toHaveBeenCalledWith(sampleReport.config, activeProfile.id);
    expect(onChange).toHaveBeenCalledWith(
      expect.objectContaining<Partial<GalvoConnectionOptions>>({
        source_kind: 'fiber',
        swap_xy: true,
        flip_x: false,
        flip_y: true,
      }),
    );
    expect(useMachineStore.getState().profiles[0].bed_width_mm).toBe(165);
    expect(screen.getByTestId('galvo-referenced-cor-hint').textContent).toContain('jcz165.cor');
  });

  it('shows an error alert if the config file fails validation', async () => {
    mocked.pickGalvoConfigFilePath.mockResolvedValueOnce('/tmp/bad.cfg');
    mocked.importGalvoConfigFile.mockRejectedValueOnce(
      'This file does not look like an EZCad2 markcfg or SeaCAD BslCAD.cfg file (missing FIELDSIZE).',
    );

    render(
      <GalvoConnectionSetup
        options={EMPTY_GALVO_CONNECTION_OPTIONS}
        onChange={vi.fn()}
        fieldWidthMm={110}
        fieldHeightMm={110}
        needsFirmware={false}
      />,
    );

    fireEvent.click(screen.getByTestId('galvo-import-config'));
    await waitFor(() => expect(screen.getByTestId('galvo-import-config-error')).toBeTruthy());
    expect(screen.getByTestId('galvo-import-config-error').textContent).toContain('FIELDSIZE');
  });
});
