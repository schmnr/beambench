import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { ProductionRunBox } from '../ProductionRunBox';
import { useFootPedal } from '../useFootPedal';
import { useFootPedalStore } from '../../../stores/footPedalStore';
import { useMachineStore } from '../../../stores/machineStore';
import { useProjectStore } from '../../../stores/projectStore';
import { useNotificationStore } from '../../../stores/notificationStore';
import { machineService } from '../../../services/machineService';
import {
  makeMachineProfile,
  makeProject,
  makeProjectObject,
  makeTextObjectData,
} from '../../../test-utils/projectFixtures';
import { defaultVariableTextConfig } from '../../../utils/variableText';
import type { GalvoIoConfig, MachineProfile } from '../../../types/machine';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null) }));
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn().mockReturnValue(new Promise(() => {})) }));

const initialProject = useProjectStore.getState();
const initialMachine = useMachineStore.getState();
const initialFootPedal = useFootPedalStore.getState();
const initialNotifications = useNotificationStore.getState();

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  useProjectStore.setState(initialProject, true);
  useMachineStore.setState(initialMachine, true);
  useFootPedalStore.setState(initialFootPedal, true);
  useNotificationStore.setState(initialNotifications, true);
});

function galvoProfileWithIo(io?: Partial<GalvoIoConfig>): MachineProfile {
  return makeMachineProfile({
    id: 'galvo-1',
    firmware_type: 'jcz',
    galvo: {
      field_width_mm: 110,
      field_height_mm: 110,
      swap_xy: false,
      flip_x: false,
      flip_y: false,
      sources: [],
      io: io
        ? {
            start_input_bit: null,
            start_active_high: false,
            require_full_pulse: false,
            stop_input_bit: null,
            stop_active_high: false,
            door_input_bit: null,
            door_active_high: false,
            done_output_bit: null,
            done_active_high: true,
            done_pulse_ms: 500,
            ...io,
          }
        : undefined,
    },
  });
}

function FootPedalHarness({
  canStart,
  onStart,
}: {
  canStart: boolean;
  onStart: (valid: () => boolean) => Promise<boolean>;
}) {
  useFootPedal(canStart, onStart);
  return <ProductionRunBox />;
}

describe('Foot pedal arming in ProductionRunBox', () => {
  it('hides foot pedal toggle on non-galvo profiles and galvo profiles without start_input_bit', () => {
    const grbl = makeMachineProfile({ id: 'grbl-1', firmware_type: 'grbl', galvo: null });
    useProjectStore.setState({ project: makeProject({ layers: [], objects: [], assets: [] }) });
    useMachineStore.setState({ profiles: [grbl], activeProfileId: grbl.id, sessionState: 'ready' });
    const { rerender } = render(<ProductionRunBox />);
    expect(screen.queryByTestId('foot-pedal-controls')).toBeNull();

    const galvoNoPin = galvoProfileWithIo({ start_input_bit: null });
    act(() => {
      useMachineStore.setState({
        profiles: [galvoNoPin],
        activeProfileId: galvoNoPin.id,
        sessionState: 'ready',
      });
    });
    rerender(<ProductionRunBox />);
    expect(screen.queryByTestId('foot-pedal-controls')).toBeNull();
  });

  it('arms foot pedal and launches guarded start when backend emits a trigger', async () => {
    const profile = galvoProfileWithIo({ start_input_bit: 2, require_full_pulse: true });
    const armSpy = vi
      .spyOn(machineService, 'setGalvoFootPedalArmed')
      .mockImplementation(async (armed) => armed);
    const startSpy = vi.fn(async (valid: () => boolean) => valid());

    useProjectStore.setState({
      project: {
        ...makeProject({ layers: [], objects: [], assets: [] }),
        production: { parts_done: 1, parts_wanted: 5 },
      },
    });
    useMachineStore.setState({
      profiles: [profile],
      activeProfileId: profile.id,
      sessionState: 'ready',
      machineStatus: {
        run_state: 'idle',
        machine_position: { x: 0, y: 0, z: 0 },
        work_position: { x: 0, y: 0, z: 0 },
        feed_rate: 0,
        spindle_speed: 0,
        feed_override: 100,
        spindle_override: 100,
        rapid_override: 100,
        pin_states: '',
      },
      capabilities: {
        can_home: false,
        can_jog: false,
        can_jog_continuous: false,
        can_unlock: false,
        can_pause_resume: true,
        can_set_origin: false,
        can_frame: true,
        can_run_job: true,
        reports_absolute_position: false,
        can_manual_fire: false,
        can_adjust_overrides: false,
        supports_rotary: true,
        supports_cylinder: true,
        supports_camera_alignment: false,
      },
    });

    render(<FootPedalHarness canStart onStart={startSpy} />);
    const toggle = screen.getByTestId('arm-foot-pedal-switch');
    await act(async () => {
      fireEvent.click(toggle);
    });
    expect(armSpy).toHaveBeenCalledWith(true);
    expect(screen.getByTestId('foot-pedal-armed-status').textContent).toContain('Input 3');

    // Simulate backend `galvo.io.foot_pedal_triggered` event.
    act(() => {
      useFootPedalStore.getState().notifyTrigger();
    });
    await waitFor(() => expect(startSpy).toHaveBeenCalledOnce());

    // Emergency Stop disarms the foot pedal automatically.
    act(() => {
      useMachineStore.setState((s) => ({ emergencyStopGeneration: s.emergencyStopGeneration + 1 }));
    });
    expect(useFootPedalStore.getState().armed).toBe(false);
    expect(armSpy).toHaveBeenCalledWith(false);
  });

  it('disarms on failure or alarm, including a pending arm and late backend events', async () => {
    const profile = galvoProfileWithIo({ start_input_bit: 2 });
    useMachineStore.setState({ profiles: [profile], activeProfileId: profile.id, sessionState: 'ready' });
    useProjectStore.setState({ project: makeProject({ layers: [], objects: [], assets: [] }) });
    let confirm!: (value: boolean) => void;
    const arm = vi.spyOn(machineService, 'setGalvoFootPedalArmed')
      .mockImplementationOnce(() => new Promise((resolve) => { confirm = resolve; }))
      .mockImplementation(async (armed) => armed);
    const start = vi.fn(async () => true);
    render(<FootPedalHarness canStart onStart={start} />);
    fireEvent.click(screen.getByTestId('arm-foot-pedal-switch'));
    act(() => { useMachineStore.setState({ sessionState: 'alarm' }); });
    expect(arm).toHaveBeenLastCalledWith(false);
    await act(async () => { confirm(true); });
    expect(arm).toHaveBeenCalledTimes(3);
    expect(arm).toHaveBeenLastCalledWith(false);
    act(() => { useFootPedalStore.getState().applyBackendArmed(true); });
    expect(useFootPedalStore.getState().armed).toBe(false);
    act(() => { useMachineStore.setState({ sessionState: 'ready' }); });
    await act(async () => { await useFootPedalStore.getState().setArmed(true); });
    expect(useFootPedalStore.getState().armed).toBe(true);
    act(() => { useMachineStore.setState({ sessionState: 'error' }); });
    expect(useFootPedalStore.getState().armed).toBe(false);
    expect(start).not.toHaveBeenCalled();
  });

  it.each([
    ['refused', async () => false],
    ['failed', async () => { throw new Error('start failed'); }],
  ])('disarms when a pressed start is %s', async (_name, start) => {
    const profile = galvoProfileWithIo({ start_input_bit: 2 });
    vi.spyOn(machineService, 'setGalvoFootPedalArmed').mockImplementation(async (armed) => armed);
    useProjectStore.setState({ project: makeProject({ layers: [], objects: [], assets: [] }) });
    useMachineStore.setState({
      profiles: [profile],
      activeProfileId: profile.id,
      sessionState: 'ready',
      machineStatus: { run_state: 'idle' } as ReturnType<typeof useMachineStore.getState>['machineStatus'],
      capabilities: { can_run_job: true } as ReturnType<typeof useMachineStore.getState>['capabilities'],
    });
    const onStart = vi.fn(start);
    render(<FootPedalHarness canStart onStart={onStart} />);
    await act(async () => { await useFootPedalStore.getState().setArmed(true); });
    await act(async () => { useFootPedalStore.getState().notifyTrigger(); });
    expect(onStart).toHaveBeenCalledOnce();
    expect(useFootPedalStore.getState().armed).toBe(false);
  });

  it('disarms and refuses start when serial range is exhausted', async () => {
    const profile = galvoProfileWithIo({ start_input_bit: 1 });
    vi.spyOn(machineService, 'setGalvoFootPedalArmed').mockImplementation(async (armed) => armed);
    const startSpy = vi.fn(async () => true);

    const exhausted = defaultVariableTextConfig('SN-{Serial}', {
      mode: 'serial_number',
      source: { ...defaultVariableTextConfig('').source, current: 11, autoAdvance: true, last: 10 },
    });
    useProjectStore.setState({
      project: makeProject({
        layers: [],
        assets: [],
        objects: [
          makeProjectObject({
            id: 'serial',
            data: makeTextObjectData({ content: 'SN-{Serial}', variable_text: exhausted }),
          }),
        ],
      }),
    });
    useMachineStore.setState({
      profiles: [profile],
      activeProfileId: profile.id,
      sessionState: 'ready',
    });

    render(<FootPedalHarness canStart onStart={startSpy} />);
    await act(async () => {
      fireEvent.click(screen.getByTestId('arm-foot-pedal-switch'));
    });
    expect(useFootPedalStore.getState().armed).toBe(true);

    act(() => {
      useFootPedalStore.getState().notifyTrigger();
    });
    expect(startSpy).not.toHaveBeenCalled();
    expect(useFootPedalStore.getState().armed).toBe(false);
  });
});
