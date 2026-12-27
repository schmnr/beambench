import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import '../../../i18n';
import { GalvoLensSlotsCard } from '../GalvoLensSlotsCard';
import { useMachineStore } from '../../../stores/machineStore';
import { machineService } from '../../../services/machineService';
import type { GalvoLensSlot } from '../../../types/machine';
import { makeJobProgress, makeMachineProfile } from '../../../test-utils/projectFixtures';

const initialMachineState = useMachineStore.getState();

afterEach(() => {
  cleanup();
  useMachineStore.setState(initialMachineState, true);
  vi.restoreAllMocks();
});

const SLOT_110: GalvoLensSlot = {
  id: 'slot-110',
  name: '110 mm F-Theta lens',
  focal_length_mm: 110,
  field_width_mm: 110,
  field_height_mm: 110,
  swap_xy: false,
  flip_x: false,
  flip_y: false,
  cor_file_path: '/cal/110.cor',
  bsl_area_profile: null,
  mirror_distance_mm: 190,
  pointer_offset_mm: [0.5, -0.25],
  pointer_scale_pct: [100, 100],
};

const SLOT_300: GalvoLensSlot = {
  id: 'slot-300',
  name: '300 mm F-Theta lens',
  focal_length_mm: 300,
  field_width_mm: 300,
  field_height_mm: 300,
  swap_xy: true,
  flip_x: false,
  flip_y: true,
  cor_file_path: '/cal/300.cor',
  bsl_area_profile: null,
  mirror_distance_mm: 460,
  pointer_offset_mm: [-2, 1.5],
  pointer_scale_pct: [98, 102],
};

function jczProfile(slots: GalvoLensSlot[] = [], activeId: string | null = null) {
  return makeMachineProfile({
    id: 'jcz-1',
    firmware_type: 'jcz',
    bed_width_mm: 110,
    bed_height_mm: 110,
    galvo: {
      field_width_mm: 110,
      field_height_mm: 110,
      swap_xy: false,
      flip_x: false,
      flip_y: false,
      pointer_offset_x_mm: 0,
      pointer_offset_y_mm: 0,
      pointer_scale_x_pct: 100,
      pointer_scale_y_pct: 100,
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
      lens_slots: slots,
      active_lens_slot_id: activeId,
    },
  });
}

describe('GalvoLensSlotsCard', () => {
  it('hides completely on non-galvo profiles', () => {
    const grbl = makeMachineProfile({ firmware_type: 'grbl' });
    const { container } = render(<GalvoLensSlotsCard profile={grbl} bsl={false} jcz={false} />);
    expect(container.firstChild).toBeNull();
  });

  it('requires a disconnect before changing JCZ lens calibration', () => {
    useMachineStore.setState({ sessionState: 'ready', jobProgress: null });
    render(<GalvoLensSlotsCard profile={jczProfile()} bsl={false} jcz={true} />);
    expect(screen.getByTestId('galvo-lens-disconnect')).toBeTruthy();
    expect((screen.getByTestId('galvo-lens-add-btn') as HTMLButtonElement).disabled).toBe(true);
  });

  it('adds a lens slot with quick-fill chips and saves via machineService', async () => {
    const profile = jczProfile();
    const saveSlot = vi.spyOn(machineService, 'saveGalvoLensSlot').mockResolvedValue(profile);
    const loadProfiles = vi.fn().mockResolvedValue(undefined);
    useMachineStore.setState({ sessionState: 'disconnected', jobProgress: null, loadProfiles });

    render(<GalvoLensSlotsCard profile={profile} bsl={false} jcz={true} />);

    expect(screen.getByTestId('galvo-lens-empty')).toBeTruthy();
    fireEvent.click(screen.getByTestId('galvo-lens-add-btn'));

    const focal = screen.getByTestId('galvo-lens-focal-input') as HTMLInputElement;
    expect(focal.value).toBe('');
    fireEvent.change(focal, { target: { value: '210' } });
    for (const mm of [150, 250]) {
      fireEvent.click(screen.getByTestId(`galvo-lens-chip-${mm}`));
      expect(focal.value).toBe('210');
      expect((screen.getByTestId('galvo-lens-width-input') as HTMLInputElement).value).toBe(String(mm));
    }
    fireEvent.click(screen.getByTestId('galvo-lens-chip-175'));
    expect((screen.getByTestId('galvo-lens-name-input') as HTMLInputElement).value).toBe(
      '175 mm F-Theta lens',
    );
    expect((screen.getByTestId('galvo-lens-focal-input') as HTMLInputElement).value).toBe('210');

    fireEvent.change(screen.getByTestId('galvo-lens-cor-input'), {
      target: { value: '/cal/175.cor' },
    });
    fireEvent.click(screen.getByTestId('galvo-lens-save-btn'));

    await waitFor(() => {
      expect(saveSlot).toHaveBeenCalledTimes(1);
    });
    const [profileId, saved] = saveSlot.mock.calls[0];
    expect(profileId).toBe('jcz-1');
    expect(saved.name).toBe('175 mm F-Theta lens');
    expect(saved.focal_length_mm).toBe(210);
    expect(saved.field_width_mm).toBe(175);
    expect(saved.field_height_mm).toBe(175);
    expect(saved.cor_file_path).toBe('/cal/175.cor');
    expect(loadProfiles).toHaveBeenCalledTimes(1);
  });

  it('activates, edits, and deletes existing lens slots', async () => {
    const profile = jczProfile([SLOT_110, SLOT_300], 'slot-110');
    const selectSlot = vi.spyOn(machineService, 'selectGalvoLensSlot').mockResolvedValue(profile);
    const saveSlot = vi.spyOn(machineService, 'saveGalvoLensSlot').mockResolvedValue(profile);
    const deleteSlot = vi.spyOn(machineService, 'deleteGalvoLensSlot').mockResolvedValue(profile);
    const loadProfiles = vi.fn().mockResolvedValue(undefined);
    useMachineStore.setState({ sessionState: 'disconnected', jobProgress: null, loadProfiles });

    render(<GalvoLensSlotsCard profile={profile} bsl={false} jcz={true} />);

    expect(screen.getByTestId('galvo-lens-active-badge-slot-110')).toBeTruthy();
    expect(screen.queryByTestId('galvo-lens-activate-slot-110')).toBeNull();
    expect(screen.getByTestId('galvo-lens-focal-slot-300').textContent).toBe('300 mm');

    // 1-click activate slot-300
    fireEvent.click(screen.getByTestId('galvo-lens-activate-slot-300'));
    await waitFor(() => {
      expect(selectSlot).toHaveBeenCalledWith('jcz-1', 'slot-300');
    });

    // Edit slot-110
    fireEvent.click(screen.getByTestId('galvo-lens-edit-slot-110'));
    fireEvent.change(screen.getByTestId('galvo-lens-name-input'), {
      target: { value: '110 mm Fine Detail' },
    });
    fireEvent.click(screen.getByTestId('galvo-lens-save-btn'));
    await waitFor(() => {
      expect(saveSlot).toHaveBeenCalledWith(
        'jcz-1',
        expect.objectContaining({ id: 'slot-110', name: '110 mm Fine Detail' }),
      );
    });

    // Delete slot-300
    fireEvent.click(screen.getByTestId('galvo-lens-delete-slot-300'));
    await waitFor(() => {
      expect(deleteSlot).toHaveBeenCalledWith('jcz-1', 'slot-300');
    });
  });

  it('disables add, activate, edit, and delete controls while a job is running', () => {
    const profile = jczProfile([SLOT_110, SLOT_300], 'slot-110');
    useMachineStore.setState({
      sessionState: 'running',
      jobProgress: makeJobProgress({ state: 'running' }),
    });

    render(<GalvoLensSlotsCard profile={profile} bsl={false} jcz={true} />);

    expect(screen.getByTestId('galvo-lens-busy-hint')).toBeTruthy();
    expect((screen.getByTestId('galvo-lens-activate-slot-300') as HTMLButtonElement).disabled).toBe(
      true,
    );
    expect((screen.getByTestId('galvo-lens-edit-slot-110') as HTMLButtonElement).disabled).toBe(
      true,
    );
    expect((screen.getByTestId('galvo-lens-delete-slot-300') as HTMLButtonElement).disabled).toBe(
      true,
    );
    expect((screen.getByTestId('galvo-lens-add-btn') as HTMLButtonElement).disabled).toBe(true);
  });
});
