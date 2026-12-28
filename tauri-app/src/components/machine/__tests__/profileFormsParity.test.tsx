import '@testing-library/jest-dom/vitest';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { DeviceSettingsDialog } from '../../dialogs/DeviceSettingsDialog';
import { shouldShowOutputPolicy } from '../ProfileOutputPolicyFields';
import { machineCapabilities } from '../../../utils/machineCapabilities';
import { MachineProfileDialog } from '../MachineProfileDialog';
import { useMachineStore } from '../../../stores/machineStore';
import { useAppStore } from '../../../stores/appStore';
import { useRemoteHostStore } from '../../../stores/remoteHostStore';
import type { MachineProfile } from '../../../types/machine';
import { makeAppSettings } from '../../../test-utils/projectFixtures';
import { chooseOptionByValue, optionValues } from '../../../test-utils/selectHelpers';
import {
  createNewProfileDraft,
  draftToProfileInput,
  isProfileDraftDirty,
  patchProfileDraft,
  profileToDraft,
  sameProfileSnapshot,
  updateProfileDraftField,
} from '../../../utils/profileDraft';

const mockInvoke = vi.fn().mockResolvedValue([]);
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => mockInvoke(...args) }));
vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn().mockReturnValue(new Promise(() => {})),
}));
vi.mock('@tauri-apps/plugin-dialog', () => ({
  open: vi.fn().mockResolvedValue(null),
  save: vi.fn().mockResolvedValue(null),
}));

const initialMachineState = useMachineStore.getState();
const initialAppState = useAppStore.getState();

function makeProfile(overrides: Partial<MachineProfile> = {}): MachineProfile {
  return {
    id: 'parity-prof-1',
    name: 'Parity Machine',
    bed_width_mm: 400,
    bed_height_mm: 300,
    max_speed_mm_min: 3000,
    max_power_percent: 100,
    s_value_max: 1000,
    homing_enabled: true,
    default_baud_rate: 115200,
    firmware_type: 'GRBL',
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
    supports_z_moves: false,
    z_move_feed_mm_min: 300,
    z_mode: 'relative_temporary',
    z_reverse_direction: false,
    optimize_z_moves: false,
    ruida_table_axis: 'disabled',
    ruida_magic_key: null,
    ...overrides,
  };
}

type EditorSurface = 'machine' | 'profiles' | 'standalone';

async function openEditor(surface: EditorSurface, profile: MachineProfile) {
  const saveProfile = vi.fn().mockResolvedValue(undefined);
  useMachineStore.setState({
    profiles: [profile],
    activeProfileId: profile.id,
    sessionState: 'disconnected',
    runtimeControllerModel: null,
    capabilities: null,
    saveProfile,
    loadProfiles: vi.fn().mockResolvedValue(undefined),
    refreshPorts: vi.fn().mockResolvedValue(undefined),
    deleteProfile: vi.fn().mockResolvedValue(undefined),
    setActiveProfile: vi.fn().mockResolvedValue(undefined),
  });
  useAppStore.setState({
    settings: makeAppSettings({ display_unit: 'mm', speed_time_unit: 'minutes' }),
  });
  useRemoteHostStore.setState({ enabled: false, busy: false });

  await act(async () => {
    if (surface === 'standalone') {
      render(<MachineProfileDialog onClose={vi.fn()} />);
    } else {
      render(<DeviceSettingsDialog onClose={vi.fn()} initialTab={surface} />);
    }
  });

  if (surface !== 'machine') {
    await act(async () => {
      fireEvent.click(screen.getByText(profile.name));
    });
  }

  const save = () => {
    fireEvent.click(
      surface === 'machine'
        ? screen.getByTestId('machine-save-btn')
        : screen.getByRole('button', { name: 'Save' }),
    );
  };

  return { saveProfile, save };
}

it('reads TopWisdom on request without replacing the profile dimensions', async () => {
  await openEditor('machine', makeProfile({ firmware_type: 'topwisdom', bed_width_mm: 500 }));
  expect(mockInvoke.mock.calls.some(call => call[0] === 'read_topwisdom_usb')).toBe(false);
  mockInvoke.mockResolvedValueOnce({ width_mm: 400, height_mm: 300, x_mm: 11, y_mm: 24 });
  fireEvent.click(screen.getByTestId('topwisdom-read'));
  expect(await screen.findByText(/400 × 300 mm/)).toHaveTextContent('X 11 mm, Y 24 mm');
  expect(screen.getByDisplayValue('500')).toBeInTheDocument();
});

beforeEach(() => {
  mockInvoke.mockReset();
  mockInvoke.mockResolvedValue([]);
});

afterEach(() => {
  cleanup();
  useMachineStore.setState(initialMachineState, true);
  useAppStore.setState(initialAppState, true);
});

describe('profileDraft canonical helpers', () => {
  it('hides G-code output fields for DSP file controllers', () => {
    for (const firmware_type of ['trocen', 'topwisdom', 'ruida']) {
      expect(shouldShowOutputPolicy(machineCapabilities(makeProfile({ firmware_type })))).toBe(false);
    }
    expect(shouldShowOutputPolicy(machineCapabilities(makeProfile()))).toBe(true);
  });

  it('deep-clones nested arrays and galvo settings without aliasing', () => {
    const original = makeProfile({
      scanning_offsets: [{ speed_mm_min: 1000, offset_mm: 0.1 }],
      galvo: {
        field_width_mm: 110,
        field_height_mm: 110,
        swap_xy: false,
        flip_x: false,
        flip_y: false,
        sources: [{ id: 'fiber', kind: 'fiber' }],
        z_axis: { enabled: true, steps_per_mm: 800, reverse: false, max_travel_mm: 20 },
      },
    });
    const draft = profileToDraft(original);
    draft.scanning_offsets[0].offset_mm = 0.25;
    draft.galvo!.z_axis!.steps_per_mm = 1600;
    draft.galvo!.sources[0].id = 'mutated';

    expect(original.scanning_offsets[0].offset_mm).toBe(0.1);
    expect(original.galvo?.z_axis?.steps_per_mm).toBe(800);
    expect(original.galvo?.sources[0].id).toBe('fiber');
  });

  it('normalizes default overrides in sameProfileSnapshot and draftToProfileInput', () => {
    const saved = makeProfile({
      speed_time_unit: undefined,
      serial_dtr_mode: undefined,
      grbl_jog_mode: undefined,
      ruida_table_axis: undefined,
      ruida_magic_key: undefined,
    });
    const draft = patchProfileDraft(profileToDraft(saved), {
      speed_time_unit: null,
      serial_dtr_mode: 'auto',
      grbl_jog_mode: 'auto',
      ruida_table_axis: 'disabled',
      ruida_magic_key: 0x88,
      ruida_two_tubes: false,
    });

    expect(sameProfileSnapshot(draft, saved)).toBe(true);
    expect(isProfileDraftDirty(draft, saved)).toBe(false);

    const payload = draftToProfileInput(
      updateProfileDraftField(draft, 'selected_camera_id', '   '),
    );
    expect(payload.selected_camera_id).toBeNull();
    expect(payload.ruida_magic_key).toBeNull();
  });

  it('creates a consistent default profile draft with Phase 2 defaults', () => {
    const fresh = createNewProfileDraft('My Laser');
    expect(fresh.name).toBe('My Laser');
    expect(fresh.origin).toBe('bottom_left');
    expect(fresh.serial_dtr_mode).toBe('auto');
    expect(fresh.grbl_jog_mode).toBe('auto');
    expect(fresh.ruida_table_axis).toBe('disabled');
    expect(fresh.ruida_magic_key).toBeNull();
    expect(fresh.z_mode).toBe('relative_temporary');
  });
});

describe('Machine profile form parity across MachineTab, ProfilesTab, and MachineProfileDialog', () => {
  const surfaces: EditorSurface[] = ['machine', 'profiles', 'standalone'];

  it.each(surfaces)('retains a concurrent camera calibration when saving %s', async (surface) => {
    const profile = makeProfile();
    const { save, saveProfile } = await openEditor(surface, profile);
    fireEvent.change(screen.getByLabelText(surface === 'machine' ? 'Bed Width (mm)' : 'Width (mm)'), {
      target: { value: '451' },
    });
    const transform = { scale: 1, rotation_deg: 0, translation_x: 0, translation_y: 0 };
    const solution = { transform, quality_score: 1, solved_at: '2026-01-01' };
    const refreshed = {
      ...profile,
      selected_camera_id: 'camera-2',
      camera_calibration: { ...solution, image_width_px: 800, image_height_px: 600, rmse_px: 0 },
      camera_alignment: { ...solution, rmse_mm: 0 },
    };
    act(() => { useMachineStore.setState({ profiles: [refreshed] }); });
    save();
    await waitFor(() => expect(saveProfile).toHaveBeenCalledWith(expect.objectContaining({
      bed_width_mm: 451,
      selected_camera_id: 'camera-2',
      camera_calibration: refreshed.camera_calibration,
      camera_alignment: refreshed.camera_alignment,
    })));
  });

  it.each(['xtool_v2', 'aliencell_wifi'])('hides G-code and laser fire options on %s', async (firmware_type) => {
    await openEditor('machine', makeProfile({ firmware_type }));
    expect(screen.queryByLabelText('S-value Max')).toBeNull();
    expect(screen.queryByTestId('serial-advanced-toggle')).toBeNull();
    expect(screen.queryByRole('checkbox', { name: /laser on when framing/i })).toBeNull();
    expect(screen.queryByRole('checkbox', { name: /fire button/i })).toBeNull();
  });

  it.each(surfaces)(
    'exposes TopRight origin, SerialAdvanced (DTR + GRBL jog), Laser Offset, and Z-Axis in %s for GRBL profiles',
    async (surface) => {
      const { saveProfile, save } = await openEditor(
        surface,
        makeProfile({ firmware_type: 'GRBL' }),
      );

      // WorkspaceOrigin::TopRight
      expect(optionValues('Origin')).toEqual(['bottom_left', 'top_left', 'top_right']);
      await chooseOptionByValue('Origin', 'top_right');

      // SerialAdvancedFields (DTR + GRBL jog mode)
      fireEvent.click(screen.getByTestId('serial-advanced-toggle'));
      await chooseOptionByValue('DTR Signal', 'off');
      await chooseOptionByValue('GRBL Jog Mode', 'g91_fallback');

      // CustomGcodeDialectEditor present on GRBL
      expect(screen.getByTestId('custom-gcode-dialect-section')).toBeInTheDocument();

      // LaserOffsetFields
      fireEvent.click(screen.getByRole('checkbox', { name: 'Enable Laser Pointer Offset' }));
      fireEvent.change(screen.getByLabelText('Pointer X Offset (mm)'), {
        target: { value: '-12.5' },
      });
      fireEvent.change(screen.getByLabelText('Pointer Y Offset (mm)'), {
        target: { value: '3.25' },
      });

      // ZAxisFields
      fireEvent.click(screen.getByRole('checkbox', { name: 'Supports Z moves' }));
      await chooseOptionByValue('Z Mode', 'absolute_work_coord');
      fireEvent.click(screen.getByTestId('z-reverse-toggle'));
      fireEvent.click(screen.getByTestId('z-optimize-toggle'));

      // Ruida-only controls must not appear on GRBL
      expect(screen.queryByTestId('ruida-magic-key-section')).toBeNull();
      expect(screen.queryByLabelText('Ruida lift table axis')).toBeNull();

      save();
      await waitFor(() => expect(saveProfile).toHaveBeenCalledOnce());
      expect(saveProfile.mock.calls[0][0]).toMatchObject({
        origin: 'top_right',
        serial_dtr_mode: 'off',
        grbl_jog_mode: 'g91_fallback',
        enable_laser_offset: true,
        laser_offset_x: -12.5,
        laser_offset_y: 3.25,
        supports_z_moves: true,
        z_mode: 'absolute_work_coord',
        z_reverse_direction: true,
        optimize_z_moves: true,
      });
    },
  );

  it.each(surfaces)(
    'gates GRBL jog mode off on non-GRBL G-code (Marlin) while keeping DTR and Z-Axis in %s',
    async (surface) => {
      await openEditor(surface, makeProfile({ firmware_type: 'marlin' }));

      fireEvent.click(screen.getByTestId('serial-advanced-toggle'));
      expect(screen.getByRole('combobox', { name: 'DTR Signal' })).toBeInTheDocument();
      expect(screen.queryByRole('combobox', { name: 'GRBL Jog Mode' })).toBeNull();
      expect(screen.getByTestId('z-axis-fields')).toBeInTheDocument();
      expect(screen.queryByTestId('ruida-magic-key-section')).toBeNull();
    },
  );

  it.each(surfaces)(
    'exposes Ruida lift table axis and magic key while hiding GRBL-only fields in %s for Ruida profiles',
    async (surface) => {
      const { saveProfile, save } = await openEditor(
        surface,
        makeProfile({ firmware_type: 'ruida', supports_z_moves: true, ruida_table_axis: 'disabled' }),
      );

      // Ruida controls present
      expect(screen.getByRole('combobox', { name: 'Ruida lift table axis' })).toBeInTheDocument();
      expect(screen.getByTestId('ruida-magic-key-section')).toBeInTheDocument();
      expect(screen.getByRole('checkbox', { name: 'Two laser tubes' })).not.toBeChecked();

      // GRBL/G-code controls strictly absent
      expect(screen.queryByTestId('serial-advanced-section')).toBeNull();
      expect(screen.queryByTestId('custom-gcode-dialect-section')).toBeNull();
      expect(screen.queryByTestId('z-axis-fields')).toBeNull();
      expect(screen.queryByText('Output policy')).toBeNull();
      expect(screen.queryByLabelText('S-value Max')).toBeNull();
      expect(screen.queryByRole('checkbox', { name: 'Enable Fire button' })).toBeNull();
      expect(screen.queryByRole('checkbox', { name: 'Laser-On Framing' })).toBeNull();

      await chooseOptionByValue('Ruida lift table axis', 'u');
      fireEvent.click(screen.getByTestId('ruida-magic-key-toggle'));
      await chooseOptionByValue(/Protocol key/i, String(0x11));
      fireEvent.click(screen.getByRole('checkbox', { name: 'Two laser tubes' }));
      for (const [axis, value] of [['x', '66.4'], ['y', '-0.38']]) {
        const input = screen.getByTestId(`ruida_head2_offset_${axis}_mm`);
        fireEvent.change(input, { target: { value } });
        fireEvent.blur(input);
      }

      save();
      await waitFor(() => expect(saveProfile).toHaveBeenCalledOnce());
      expect(saveProfile.mock.calls[0][0]).toMatchObject({
        ruida_table_axis: 'u',
        supports_z_moves: false,
        ruida_magic_key: 0x11,
        ruida_two_tubes: true,
        ruida_head2_offset_x_mm: 66.4,
        ruida_head2_offset_y_mm: -0.38,
      });
    },
  );

  it.each(surfaces)(
    'hides GRBL-only, Z-axis, and Ruida-only fields in %s for Lihuiyu profiles',
    async (surface) => {
      await openEditor(surface, makeProfile({ firmware_type: 'lihuiyu' }));

      expect(screen.queryByText('Output policy')).toBeNull();
      expect(screen.queryByTestId('serial-advanced-section')).toBeNull();
      expect(screen.queryByTestId('custom-gcode-dialect-section')).toBeNull();
      expect(screen.queryByTestId('z-axis-fields')).toBeNull();
      expect(screen.queryByTestId('ruida-magic-key-section')).toBeNull();
      expect(screen.queryByLabelText('Ruida lift table axis')).toBeNull();
      expect(screen.queryByLabelText('S-value Max')).toBeNull();
      expect(screen.queryByRole('combobox', { name: 'Baud Rate' })).toBeNull();
      expect(screen.queryByRole('checkbox', { name: 'Enable Fire button' })).toBeNull();
      expect(screen.queryByRole('checkbox', { name: 'Laser-On Framing' })).toBeNull();
    },
  );

  it.each(surfaces)(
    'hides gantry, GRBL, Ruida, and offset controls in %s for Galvo profiles',
    async (surface) => {
      await openEditor(
        surface,
        makeProfile({
          firmware_type: 'jcz',
          galvo: {
            field_width_mm: 110,
            field_height_mm: 110,
            swap_xy: false,
            flip_x: false,
            flip_y: false,
            sources: [{ id: 'fiber', kind: 'fiber' }],
          },
        }),
      );

      expect(screen.queryByRole('combobox', { name: 'Origin' })).toBeNull();
      expect(screen.queryByRole('checkbox', { name: 'Homing' })).toBeNull();
      expect(screen.queryByRole('combobox', { name: 'Baud Rate' })).toBeNull();
      expect(screen.queryByText('Output policy')).toBeNull();
      expect(screen.queryByTestId('serial-advanced-section')).toBeNull();
      expect(screen.queryByTestId('custom-gcode-dialect-section')).toBeNull();
      expect(screen.queryByTestId('z-axis-fields')).toBeNull();
      expect(screen.queryByTestId('ruida-magic-key-section')).toBeNull();
      expect(screen.queryByLabelText('Ruida lift table axis')).toBeNull();
      expect(screen.queryByTestId('laser-offset-fields')).toBeNull();
      expect(screen.getByRole('checkbox', { name: 'Enable Dot Width Correction' })).toBeInTheDocument();
    },
  );
});
