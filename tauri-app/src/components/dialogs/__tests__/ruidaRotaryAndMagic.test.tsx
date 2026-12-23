import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { RuidaMagicKeyField } from '../RuidaMagicKeyField';
import { RuidaRotarySection } from '../RuidaRotarySection';
import { RotaryQuickControl } from '../../machine/RotaryQuickControl';
import { DeviceSettingsDialog } from '../DeviceSettingsDialog';
import { machineService } from '../../../services/machineService';
import { useMachineStore } from '../../../stores/machineStore';
import { useRemoteHostStore } from '../../../stores/remoteHostStore';
import { effectiveStartFrom, rotaryUsesCurrentPosition } from '../../../utils/startFrom';
import {
  chooseOptionByValueSync,
  optionValues,
  selectedOptionValue,
} from '../../../test-utils/selectHelpers';
import { RUIDA_MAGIC_KEYS, type MachineProfile } from '../../../types/machine';

const mockInvoke = vi.fn().mockResolvedValue(null);
vi.mock('@tauri-apps/api/core', () => ({ invoke: (...args: unknown[]) => mockInvoke(...args) }));
vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn().mockReturnValue(new Promise(() => {})),
}));

const initialMachineState = useMachineStore.getState();

function makeRuidaProfile(overrides: Partial<MachineProfile> = {}): MachineProfile {
  return {
    id: 'ruida-profile-1',
    name: 'Ruida 6445G',
    bed_width_mm: 700,
    bed_height_mm: 500,
    max_speed_mm_min: 18000,
    max_power_percent: 100,
    s_value_max: 1000,
    homing_enabled: true,
    default_baud_rate: 115200,
    firmware_type: 'ruida',
    notes: '',
    origin: 'top_right',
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
    ruida_table_axis: 'disabled',
    ruida_magic_key: null,
    ruida_rotary_axis: 'y',
    ruida_rotary_steps_per_rotation: 10000,
    rotary_enabled: false,
    rotary_type: 'roller',
    rotary_axis: 'y',
    rotary_mm_per_rotation: 50,
    rotary_roller_diameter_mm: 20,
    rotary_object_diameter_mm: 75,
    rotary_reverse_direction: false,
    ...overrides,
  };
}

beforeEach(() => {
  mockInvoke.mockReset();
  mockInvoke.mockResolvedValue(null);
  useRemoteHostStore.setState({ enabled: false, busy: false });
});

afterEach(() => {
  cleanup();
  act(() => {
    useMachineStore.setState(initialMachineState, true);
  });
  vi.restoreAllMocks();
});

describe('RuidaMagicKeyField', () => {
  it('stays collapsed by default for standard 0x88 and expands to expose all 16 documented keys', () => {
    const onChange = vi.fn();
    render(<RuidaMagicKeyField value={null} onChange={onChange} />);

    expect(screen.getByTestId('ruida-magic-key-toggle').getAttribute('aria-expanded')).toBe(
      'false',
    );
    expect(screen.queryByTestId('ruida-magic-key-controls')).toBeNull();

    fireEvent.click(screen.getByTestId('ruida-magic-key-toggle'));
    expect(screen.getByTestId('ruida-magic-key-controls')).toBeTruthy();

    expect(optionValues(/Protocol key/i)).toEqual(RUIDA_MAGIC_KEYS.map((key) => String(key)));
    expect(selectedOptionValue(/Protocol key/i)).toBe(String(0x88));

    chooseOptionByValueSync(/Protocol key/i, String(0x11));
    expect(onChange).toHaveBeenCalledWith(0x11);
  });

  it('auto-expands when an alternate magic key is configured and maps 0x88 back to null', () => {
    const onChange = vi.fn();
    render(<RuidaMagicKeyField value={0x11} onChange={onChange} />);

    expect(screen.getByTestId('ruida-magic-key-controls')).toBeTruthy();
    expect(selectedOptionValue(/Protocol key/i)).toBe(String(0x11));

    chooseOptionByValueSync(/Protocol key/i, String(0x88));
    expect(onChange).toHaveBeenCalledWith(null);
  });
});

describe('RuidaRotarySection', () => {
  it('renders Y-vs-U axis selector, steps per rotation, diameters, checklist banner, Apply & Verify, and Test 360°', async () => {
    const applySpy = vi.spyOn(machineService, 'ruidaApplyRotarySettings').mockResolvedValue({
      verified: true,
      enabled: true,
      axis: 'u',
      steps_per_rotation: 12000,
      diameter_mm: 24,
      system_settings_raw: 0x0002,
      u_axis_control_raw: 0x0001,
      requires_power_cycle: true,
      requires_esc_homing_skip: false,
    });
    const testSpy = vi.spyOn(machineService, 'ruidaRotaryTestTurn').mockResolvedValue({
      axis: 'u',
      diameter_mm: 24,
      circumference_mm: Math.PI * 24,
      reverse_direction: true,
      speed_mm_min: 1200,
    });
    const updateField = vi.fn();

    const editor = (reverse: boolean, steps = 12000) => (
      <RuidaRotarySection
        profile={makeRuidaProfile({
          rotary_enabled: true,
          ruida_rotary_axis: 'u',
          ruida_rotary_steps_per_rotation: steps,
          rotary_reverse_direction: reverse,
          rotary_type: 'roller',
          rotary_roller_diameter_mm: 24,
          rotary_object_diameter_mm: 80,
        })}
        displayUnit="mm"
        sessionState="ready"
        connectedToRuida
        updateField={updateField}
      />
    );
    const { rerender } = render(editor(true));

    expect(screen.getByTestId('ruida-rotary-checklist-banner')).toBeTruthy();
    expect(screen.getByText('Reverse test turn only')).toBeTruthy();
    expect(selectedOptionValue(/Rotary Axis/i)).toBe('u');
    expect(screen.getByTestId('ruida-rotary-roller-diameter')).toBeTruthy();
    expect(screen.getByTestId('ruida-rotary-object-diameter')).toBeTruthy();

    chooseOptionByValueSync(/Rotary Axis/i, 'y');
    expect(updateField).toHaveBeenCalledWith('ruida_rotary_axis', 'y');

    fireEvent.click(screen.getByTestId('ruida-rotary-apply-verify'));
    await waitFor(() => {
      expect(applySpy).toHaveBeenCalledWith({
        enabled: true,
        axis: 'u',
        rotary_type: 'roller',
        steps_per_rotation: 12000,
        roller_diameter_mm: 24,
        object_diameter_mm: 80,
      });
      expect(screen.getByTestId('ruida-rotary-verified-notice')).toBeTruthy();
    });

    fireEvent.click(screen.getByTestId('ruida-rotary-test-360'));
    await waitFor(() => {
      expect(testSpy).toHaveBeenCalledWith({
        steps_per_rotation: 12000,
        axis: 'u',
        rotary_type: 'roller',
        roller_diameter_mm: 24,
        object_diameter_mm: 80,
        reverse_direction: true,
      });
      expect(screen.getByTestId('ruida-rotary-test-done')).toBeTruthy();
    });

    rerender(editor(false));
    expect(screen.queryByTestId('ruida-rotary-test-done')).toBeNull();
    expect(screen.getByTestId('ruida-rotary-verified-notice')).toBeTruthy();
    fireEvent.click(screen.getByTestId('ruida-rotary-test-360'));
    await screen.findByTestId('ruida-rotary-test-done');
    expect(testSpy).toHaveBeenLastCalledWith(expect.objectContaining({ reverse_direction: false }));
    expect(applySpy).toHaveBeenCalledTimes(1);
    rerender(editor(false, 13000));
    expect((screen.getByTestId('ruida-rotary-test-360') as HTMLButtonElement).disabled).toBe(true);
    expect(screen.queryByTestId('ruida-rotary-verified-notice')).toBeNull();
  });

  it('keeps Apply available to disable rotary and blocks an unverified turn', async () => {
    const apply = vi
      .spyOn(machineService, 'ruidaApplyRotarySettings')
      .mockRejectedValueOnce(new Error('controller offline'));
    render(
      <RuidaRotarySection
        profile={makeRuidaProfile({ rotary_enabled: false })}
        displayUnit="mm"
        sessionState="ready"
        connectedToRuida
        updateField={vi.fn()}
      />,
    );
    expect((screen.getByTestId('ruida-rotary-test-360') as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(screen.getByTestId('ruida-rotary-apply-verify'));
    await screen.findByTestId('ruida-rotary-error');
    expect(apply).toHaveBeenCalledWith(expect.objectContaining({ enabled: false }));
  });

  it('disables live EEPROM/test actions when not connected to an idle Ruida controller', () => {
    render(
      <RuidaRotarySection
        profile={makeRuidaProfile({ rotary_enabled: true })}
        displayUnit="mm"
        sessionState="disconnected"
        connectedToRuida={false}
        updateField={vi.fn()}
      />,
    );

    expect((screen.getByTestId('ruida-rotary-apply-verify') as HTMLButtonElement).disabled).toBe(
      true,
    );
    expect((screen.getByTestId('ruida-rotary-test-360') as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByTestId('ruida-rotary-connect-hint')).toBeTruthy();
    expect(screen.getByTestId('ruida-rotary-checklist-banner').textContent).toContain('Esc');
  });

  it('locks Start From to Current Position on active Ruida rotary and shows Ruida axis in RotaryQuickControl', () => {
    const ruidaRotaryProfile = makeRuidaProfile({
      rotary_enabled: true,
      ruida_rotary_axis: 'u',
    });
    expect(rotaryUsesCurrentPosition(ruidaRotaryProfile)).toBe(true);
    expect(effectiveStartFrom({ start_from: 'absolute_coords' }, ruidaRotaryProfile)).toBe(
      'current_position',
    );

    render(<RotaryQuickControl profile={ruidaRotaryProfile} displayUnit="mm" onToggle={vi.fn()} />);
    expect(screen.getByTestId('rotary-active-pill').textContent).toContain('Axis U');
  });
});

describe('DeviceSettingsDialog Ruida gating', () => {
  it('mounts RuidaMagicKeyField only on Ruida selection and RuidaRotarySection only on Ruida profiles', async () => {
    const ruidaProfile = makeRuidaProfile({ rotary_enabled: true });
    const saveProfile = vi.fn().mockResolvedValue(ruidaProfile);
    act(() => {
      useMachineStore.setState({
        profiles: [ruidaProfile],
        activeProfileId: ruidaProfile.id,
        sessionState: 'disconnected',
        runtimeControllerModel: null,
        capabilities: null,
        controllerSelection: { mode: 'known_driver', driver: 'ruida' },
        saveProfile,
        refreshPorts: vi.fn().mockResolvedValue(undefined),
      });
    });

    const { rerender } = render(<DeviceSettingsDialog onClose={vi.fn()} />);

    // Connection tab shows Ruida protocol key selector when Ruida driver is selected.
    expect(screen.getByTestId('ruida-magic-key-section')).toBeTruthy();

    // Switch to Machine tab -> RuidaRotarySection is mounted inside rotary settings.
    fireEvent.click(screen.getByTestId('tab-machine'));
    expect(await screen.findByTestId('ruida-rotary-section')).toBeTruthy();

    // Switch to a GRBL profile -> neither RuidaMagicKeyField nor RuidaRotarySection appears.
    const grblProfile = makeRuidaProfile({
      id: 'grbl-profile-1',
      name: 'GRBL Diode',
      firmware_type: 'grbl',
      rotary_enabled: true,
    });
    act(() => {
      useMachineStore.setState({
        profiles: [grblProfile],
        activeProfileId: grblProfile.id,
        controllerSelection: { mode: 'known_driver', driver: 'grbl' },
      });
    });
    rerender(<DeviceSettingsDialog onClose={vi.fn()} />);
    expect(screen.queryByTestId('ruida-rotary-section')).toBeNull();

    fireEvent.click(screen.getByTestId('tab-connection'));
    expect(screen.queryByTestId('ruida-magic-key-section')).toBeNull();
  });
});
