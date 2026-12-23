import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import '../../../i18n';
import { GalvoRedDotAlignmentWizard } from '../GalvoRedDotAlignmentWizard';
import { useMachineStore } from '../../../stores/machineStore';
import { machineService } from '../../../services/machineService';
import {
  makeJobProgress,
  makeMachineProfile,
  makeMachineStatus,
} from '../../../test-utils/projectFixtures';

const initialMachineState = useMachineStore.getState();

afterEach(() => {
  cleanup();
  useMachineStore.setState(initialMachineState, true);
  vi.restoreAllMocks();
});

function makeJczProfile() {
  return makeMachineProfile({
    id: 'galvo-jcz-1',
    firmware_type: 'jcz',
    frame_continuously: true,
    rotary_enabled: false,
    galvo: {
      field_width_mm: 110,
      field_height_mm: 110,
      swap_xy: false,
      flip_x: false,
      flip_y: false,
      pointer_offset_x_mm: 1.0,
      pointer_offset_y_mm: -0.5,
      pointer_scale_x_pct: 100,
      pointer_scale_y_pct: 100,
      sources: [
        {
          id: 'fiber-1',
          name: 'MOPA Fiber',
          kind: 'fiber',
          max_power_percent: 100,
          frequency_khz_min: 20,
          frequency_khz_max: 200,
          default_frequency_khz: 40,
          adjustable_pulse_width: true,
          pulse_widths_ns: [60, 100, 200],
        },
        {
          id: 'diode-2',
          name: 'Blue Diode',
          kind: 'diode',
          max_power_percent: 100,
          frequency_khz_min: 1,
          frequency_khz_max: 50,
          default_frequency_khz: 20,
          adjustable_pulse_width: false,
          pulse_widths_ns: [],
        },
      ],
    },
  });
}

function makeBslProfile() {
  return makeMachineProfile({
    id: 'galvo-bsl-1',
    firmware_type: 'bsl',
    frame_continuously: true,
    rotary_enabled: false,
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
          pulse_widths_ns: [100, 200],
        },
      ],
    },
  });
}

function setConnectedIdle(profileId: string) {
  const finishFraming = vi.fn().mockResolvedValue(undefined);
  const emergencyStop = vi.fn().mockResolvedValue(undefined);
  const loadProfiles = vi.fn().mockResolvedValue(undefined);
  useMachineStore.setState({
    sessionState: 'ready',
    activeProfileId: profileId,
    machineStatus: makeMachineStatus({ run_state: 'idle' }),
    jobProgress: null,
    finishFraming,
    emergencyStop,
    loadProfiles,
  });
  return { finishFraming, emergencyStop, loadProfiles };
}

describe('GalvoRedDotAlignmentWizard', () => {
  it('walks through all 4 steps, burns square, nudges live frame, stops framing, and saves pointer', async () => {
    const profile = makeJczProfile();
    const { loadProfiles } = setConnectedIdle(profile.id);
    const burnSpy = vi
      .spyOn(machineService, 'galvoBurnRedDotTestSquare')
      .mockResolvedValue(makeJobProgress({ state: 'completed' }));
    const frameSpy = vi
      .spyOn(machineService, 'galvoFrameRedDotTestSquare')
      .mockResolvedValue(
        makeJobProgress({
          state: 'running',
          continuous_frame: { id: 'frame-jcz-42', finishing: false },
        }),
      );
    const cancelSpy = vi.spyOn(machineService, 'cancelJob').mockResolvedValue(undefined);
    const saveSpy = vi.spyOn(machineService, 'setGalvoPointer').mockResolvedValue(profile);
    const onClose = vi.fn();
    const onSaved = vi.fn();

    render(
      <GalvoRedDotAlignmentWizard
        profile={profile}
        bsl={false}
        jcz={true}
        onClose={onClose}
        onSaved={onSaved}
      />,
    );

    // Step 1: Setup — safety eyewear banner, default 25 mm square, multi-source picker visible.
    expect(screen.getByTestId('red-dot-wizard-step-1')).toBeTruthy();
    expect(screen.getByTestId('red-dot-wizard-safety-banner')).toBeTruthy();
    expect(screen.getByTestId('red-dot-source-select')).toBeTruthy();

    fireEvent.click(screen.getByTestId('red-dot-wizard-next'));

    // Step 2: Burn Reference
    expect(screen.getByTestId('red-dot-wizard-step-2')).toBeTruthy();
    fireEvent.click(screen.getByTestId('red-dot-burn-button'));
    await waitFor(() =>
      expect(burnSpy).toHaveBeenCalledWith({
        sizeMm: 25,
        speedMmS: 1000,
        powerPct: 20,
        frequencyKhz: 40,
        pulseWidthNs: 60,
        sourceId: 'fiber-1',
      }),
    );
    expect(await screen.findByTestId('red-dot-burn-complete')).toBeTruthy();

    // Advance to Step 3: Live Align — starts continuous red-dot frame automatically.
    fireEvent.click(screen.getByTestId('red-dot-wizard-next'));
    expect(screen.getByTestId('red-dot-wizard-step-3')).toBeTruthy();
    await waitFor(() =>
      expect(frameSpy).toHaveBeenCalledWith(25, [1, -0.5], [100, 100]),
    );

    // Fine nudge +X (+0.1 mm) and +Y (+0.1 mm).
    fireEvent.click(screen.getByTestId('nudge-offset-x-plus'));
    await waitFor(() =>
      expect(frameSpy).toHaveBeenCalledWith(25, [1.1, -0.5], [100, 100]),
    );

    // Switch to coarse offset (±1.0 mm) and nudge -Y (-1.0 mm).
    fireEvent.click(screen.getByRole('radio', { name: 'Coarse (±1.0 mm)' }));
    fireEvent.click(screen.getByTestId('nudge-offset-y-minus'));
    await waitFor(() =>
      expect(frameSpy).toHaveBeenCalledWith(25, [1.1, -1.5], [100, 100]),
    );

    // Fine scale X (+0.2%) and coarse scale Y (-1.0%).
    fireEvent.click(screen.getByTestId('nudge-scale-x-plus'));
    await waitFor(() =>
      expect(frameSpy).toHaveBeenCalledWith(25, [1.1, -1.5], [100.2, 100]),
    );
    fireEvent.click(screen.getByRole('radio', { name: 'Coarse (±1.0%)' }));
    fireEvent.click(screen.getByTestId('nudge-scale-y-minus'));
    await waitFor(() =>
      expect(frameSpy).toHaveBeenCalledWith(25, [1.1, -1.5], [100.2, 99]),
    );

    // Step 4: Review and Save
    fireEvent.click(screen.getByTestId('red-dot-wizard-next'));
    expect(screen.getByTestId('red-dot-wizard-step-4')).toBeTruthy();
    expect(screen.getByTestId('red-dot-summary-offset-x').textContent).toBe('1.1 mm');
    expect(screen.getByTestId('red-dot-summary-offset-y').textContent).toBe('-1.5 mm');
    expect(screen.getByTestId('red-dot-summary-scale-x').textContent).toBe('100.2%');
    expect(screen.getByTestId('red-dot-summary-scale-y').textContent).toBe('99%');

    fireEvent.click(screen.getByTestId('red-dot-wizard-save'));

    await waitFor(() => expect(cancelSpy).toHaveBeenCalledExactlyOnceWith('frame-jcz-42'));
    await waitFor(() =>
      expect(saveSpy).toHaveBeenCalledWith(profile.id, [1.1, -1.5], [100.2, 99]),
    );
    await waitFor(() => expect(loadProfiles).toHaveBeenCalled());
    expect(onSaved).toHaveBeenCalled();
    expect(onClose).toHaveBeenCalled();
  });

  it('allows skipping burn and ALWAYS stops active BSL framing without saving on cancel', async () => {
    const profile = makeBslProfile();
    const { emergencyStop } = setConnectedIdle(profile.id);
    const frameSpy = vi
      .spyOn(machineService, 'galvoFrameRedDotTestSquare')
      .mockResolvedValue(null);
    const saveSpy = vi.spyOn(machineService, 'setGalvoPointer').mockResolvedValue(profile);
    const onClose = vi.fn();

    render(
      <GalvoRedDotAlignmentWizard
        profile={profile}
        bsl={true}
        jcz={false}
        onClose={onClose}
      />,
    );

    fireEvent.click(screen.getByTestId('red-dot-wizard-next'));
    // Skip burn directly to Live Align
    fireEvent.click(screen.getByTestId('red-dot-skip-burn-button'));
    expect(screen.getByTestId('red-dot-wizard-step-3')).toBeTruthy();

    await waitFor(() =>
      expect(frameSpy).toHaveBeenCalledWith(25, [0, 0], [100, 100]),
    );

    // Nudge once, then Cancel without saving.
    fireEvent.click(screen.getByTestId('nudge-offset-x-minus'));
    await waitFor(() =>
      expect(frameSpy).toHaveBeenCalledWith(25, [-0.1, 0], [100, 100]),
    );

    fireEvent.click(screen.getByTestId('red-dot-wizard-cancel'));
    await waitFor(() => expect(emergencyStop).toHaveBeenCalled());
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(saveSpy).not.toHaveBeenCalled();
  });

  it('stops a BSL square whose start resolves after cancel', async () => {
    const profile = makeBslProfile();
    const { emergencyStop } = setConnectedIdle(profile.id);
    let confirm!: (value: null) => void;
    const frame = vi.spyOn(machineService, 'galvoFrameRedDotTestSquare')
      .mockImplementation(() => new Promise((resolve) => { confirm = resolve; }));
    const onClose = vi.fn();
    render(<GalvoRedDotAlignmentWizard profile={profile} bsl jcz={false} onClose={onClose} />);
    fireEvent.click(screen.getByTestId('red-dot-wizard-next'));
    fireEvent.click(screen.getByTestId('red-dot-skip-burn-button'));
    await waitFor(() => expect(frame).toHaveBeenCalled());
    fireEvent.click(screen.getByTestId('red-dot-wizard-cancel'));
    confirm(null);
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(emergencyStop).toHaveBeenCalledOnce();
  });

  it('drops queued nudges on stop and waits for an explicit restart after reconnect', async () => {
    const profile = makeBslProfile();
    const { emergencyStop } = setConnectedIdle(profile.id);
    let confirm!: (value: null) => void;
    const frame = vi.spyOn(machineService, 'galvoFrameRedDotTestSquare')
      .mockResolvedValue(null)
      .mockImplementationOnce(() => new Promise((resolve) => { confirm = resolve; }));
    render(<GalvoRedDotAlignmentWizard profile={profile} bsl jcz={false} onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('red-dot-wizard-next'));
    fireEvent.click(screen.getByTestId('red-dot-skip-burn-button'));
    fireEvent.click(screen.getByTestId('nudge-offset-x-plus'));
    await act(async () => {
      useMachineStore.setState((s) => ({ emergencyStopGeneration: s.emergencyStopGeneration + 1 }));
      confirm(null);
    });
    act(() => { useMachineStore.setState({ sessionState: 'disconnected' }); });
    act(() => { useMachineStore.setState({ sessionState: 'ready' }); });
    fireEvent.click(screen.getByTestId('nudge-offset-x-plus'));
    expect(emergencyStop).not.toHaveBeenCalled();
    expect(frame).toHaveBeenCalledOnce();
    await act(async () => { fireEvent.click(screen.getByTestId('red-dot-restart-frame-button')); });
    expect(frame).toHaveBeenCalledTimes(2);
    expect(frame).toHaveBeenLastCalledWith(25, [0.2, 0], [100, 100]);
    expect(screen.queryByTestId('red-dot-restart-frame-button')).toBeNull();
  });

  it('clamps nudges to ±25 mm offset and 50–150% scale bounds', async () => {
    const profile = makeBslProfile();
    profile.galvo!.pointer_offset_x_mm = 24.5;
    profile.galvo!.pointer_scale_x_pct = 149.5;
    setConnectedIdle(profile.id);
    const frameSpy = vi
      .spyOn(machineService, 'galvoFrameRedDotTestSquare')
      .mockResolvedValue(null);

    render(
      <GalvoRedDotAlignmentWizard
        profile={profile}
        bsl={true}
        jcz={false}
        onClose={vi.fn()}
      />,
    );

    fireEvent.click(screen.getByTestId('red-dot-wizard-next'));
    fireEvent.click(screen.getByTestId('red-dot-skip-burn-button'));
    await waitFor(() =>
      expect(frameSpy).toHaveBeenCalledWith(25, [24.5, 0], [149.5, 100]),
    );

    fireEvent.click(screen.getByRole('radio', { name: 'Coarse (±1.0 mm)' }));
    fireEvent.click(screen.getByTestId('nudge-offset-x-plus'));
    await waitFor(() =>
      expect(frameSpy).toHaveBeenCalledWith(25, [25, 0], [149.5, 100]),
    );

    fireEvent.click(screen.getByRole('radio', { name: 'Coarse (±1.0%)' }));
    fireEvent.click(screen.getByTestId('nudge-scale-x-plus'));
    await waitFor(() =>
      expect(frameSpy).toHaveBeenCalledWith(25, [25, 0], [150, 100]),
    );
  });
});
