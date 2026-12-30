import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { open } from '@tauri-apps/plugin-dialog';
import {
  galvoFieldCalService,
  type FieldCalPaper,
  type FieldCalPhotoAnalysis,
  type FieldCalSheetPlan,
  type FieldCalSolveResult,
} from '../../../services/galvoFieldCalService';
import { machineService } from '../../../services/machineService';
import { useMachineStore } from '../../../stores/machineStore';
import {
  makeJobProgress,
  makeMachineProfile,
  makeMachineStatus,
} from '../../../test-utils/projectFixtures';
import { GalvoFieldCalibrationDialog } from '../GalvoFieldCalibrationDialog';

vi.mock('@tauri-apps/plugin-dialog', () => ({
  open: vi.fn(),
  save: vi.fn(),
}));

function makePlan(paper: FieldCalPaper, widthMm: number, heightMm: number): FieldCalSheetPlan {
  const top = Math.min(widthMm, heightMm) * 0.8;
  const diag = Math.hypot(top, top);
  return {
    paper,
    sheet: {
      paperW: paper === 'a3' ? 297 : 210,
      paperH: paper === 'a3' ? 420 : 297,
      ring: 8,
      perSide: 5,
      ox: 105,
      oy: 148.5,
      boxHalf: 44,
    },
    layout: {
      n: 9,
      hx: widthMm * 0.4,
      hy: heightMm * 0.4,
      cx: 0,
      cy: 0,
    },
    shortOfField: false,
    expectedTopMm: top,
    expectedLeftMm: top,
    expectedDiagonalMm: diag,
    burnPaths: [],
    outline: [],
  };
}

const sampleSolve: FieldCalSolveResult = {
  correction: {
    on: true,
    hx: 44,
    hy: 44,
    px: [],
    py: [],
    n: 9,
    gx: [],
    gy: [],
    date: '2026-12-21',
    beforeMaxMm: 1.42,
    beforeRmsMm: 0.68,
    afterMaxMm: 0.08,
    afterRmsMm: 0.03,
    scaleXPct: 99.4,
    scaleYPct: 100.2,
    dots: 81,
    basis: 'ruler',
  },
  points: [],
};

const samplePhotoAnalysis: FieldCalPhotoAnalysis = {
  read: {
    width: 1200,
    height: 900,
    sheet: true,
    printed: [],
    cameraRmsMm: 0.12,
    corners: [
      [0, 0],
      [1, 0],
      [1, 1],
      [0, 1],
    ],
    dots: [{ i: 0, j: 0, x: 0, y: 0, sx: 0, sy: 0 }],
    missing: [],
    scan: false,
  },
  detectedPaper: 'a4',
  detectedDpi: null,
  previewJpegBase64: '',
  previewWidth: 0,
  previewHeight: 0,
};

function clickTab(name: RegExp) {
  fireEvent.click(screen.getByRole('tab', { name }));
}

async function solveViaRuler() {
  await waitFor(() => {
    expect(screen.getByTestId('galvo-field-cal-summary')).toBeTruthy();
  });
  clickTab(/2\. Measure/i);
  fireEvent.click(screen.getByTestId('galvo-field-cal-mode-ruler'));
  fireEvent.click(screen.getByTestId('galvo-field-cal-solve-ruler'));
  await waitFor(() => {
    expect(screen.getByTestId('galvo-field-cal-results')).toBeTruthy();
  });
}

function expectExportDisabled() {
  expect(screen.queryByTestId('galvo-field-cal-results')).toBeNull();
  expect(screen.getByTestId('galvo-field-cal-solve-first')).toBeTruthy();
  expect((screen.getByTestId('galvo-field-cal-export-jcz') as HTMLButtonElement).disabled).toBe(true);
  expect((screen.getByTestId('galvo-field-cal-export-bsl') as HTMLButtonElement).disabled).toBe(true);
}

const initialMachineState = useMachineStore.getState();

function makeGalvoProfile(overrides: Record<string, unknown> = {}) {
  return makeMachineProfile({
    id: 'jcz-field-cal',
    firmware_type: 'jcz',
    rotary_enabled: false,
    galvo: {
      field_width_mm: 110,
      field_height_mm: 110,
      swap_xy: false,
      flip_x: false,
      flip_y: false,
      sources: [
        {
          id: 'fiber-1',
          name: 'Fiber 1064nm',
          kind: 'fiber',
          max_power_percent: 100,
          frequency_khz_min: 20,
          frequency_khz_max: 200,
          default_frequency_khz: 40,
          adjustable_pulse_width: true,
          pulse_widths_ns: [20, 60, 200],
        },
        {
          id: 'diode-1',
          name: 'Diode',
          kind: 'diode',
          max_power_percent: 80,
          frequency_khz_min: 20,
          frequency_khz_max: 150,
          default_frequency_khz: 50,
          adjustable_pulse_width: false,
          pulse_widths_ns: [],
        },
      ],
    },
    ...overrides,
  });
}

describe('GalvoFieldCalibrationDialog', () => {
  beforeEach(() => {
    useMachineStore.setState(initialMachineState, true);
    vi.spyOn(galvoFieldCalService, 'planSheet').mockImplementation(async (paper, w, h) =>
      makePlan(paper, w, h),
    );
    vi.spyOn(galvoFieldCalService, 'solveFromRuler').mockResolvedValue(sampleSolve);
    vi.spyOn(galvoFieldCalService, 'solveFromPhoto').mockResolvedValue(sampleSolve);
    vi.spyOn(galvoFieldCalService, 'analyzePhoto').mockResolvedValue(samplePhotoAnalysis);
    vi.spyOn(galvoFieldCalService, 'frameFieldCalPattern').mockResolvedValue(
      makeJobProgress({
        state: 'running',
        continuous_frame: { id: 'fc-frame-1', finishing: false },
      }),
    );
    vi.spyOn(galvoFieldCalService, 'burnFieldCalPattern').mockResolvedValue(
      makeJobProgress({ state: 'running' }),
    );
    vi.spyOn(machineService, 'finishFraming').mockResolvedValue(undefined);
    vi.spyOn(machineService, 'cancelJob').mockResolvedValue(undefined);
    vi.spyOn(machineService, 'emergencyStop').mockResolvedValue(undefined);
    vi.mocked(open).mockReset();
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    useMachineStore.setState(initialMachineState, true);
  });

  it('disables export before solving and enables export after solving from ruler measurements', async () => {
    render(<GalvoFieldCalibrationDialog onClose={vi.fn()} />);

    await waitFor(() => {
      expect(screen.getByTestId('galvo-field-cal-summary')).toBeTruthy();
    });

    clickTab(/3\. Export/i);
    expectExportDisabled();

    clickTab(/1\. Sheet/i);
    await solveViaRuler();

    expect((screen.getByTestId('galvo-field-cal-export-jcz') as HTMLButtonElement).disabled).toBe(false);
    expect((screen.getByTestId('galvo-field-cal-export-bsl') as HTMLButtonElement).disabled).toBe(false);
  });

  it('invalidates solved results and disables export when fieldWidthMm changes', async () => {
    const planSpy = vi.spyOn(galvoFieldCalService, 'planSheet');
    render(<GalvoFieldCalibrationDialog onClose={vi.fn()} />);
    await solveViaRuler();

    clickTab(/1\. Sheet/i);
    fireEvent.change(screen.getByTestId('galvo-field-cal-width'), { target: { value: '150' } });
    await waitFor(() => {
      expect(planSpy).toHaveBeenCalledWith('a4', 150, 110);
      expect(screen.getByTestId('galvo-field-cal-summary')).toBeTruthy();
    });

    clickTab(/3\. Export/i);
    expectExportDisabled();
  });

  it('invalidates solved results and disables export when paper size changes', async () => {
    const planSpy = vi.spyOn(galvoFieldCalService, 'planSheet');
    render(<GalvoFieldCalibrationDialog onClose={vi.fn()} />);
    await solveViaRuler();

    clickTab(/1\. Sheet/i);
    fireEvent.click(screen.getByTestId('galvo-field-cal-paper'));
    fireEvent.click(screen.getByRole('option', { name: 'Letter' }));
    await waitFor(() => {
      expect(planSpy).toHaveBeenCalledWith('letter', 110, 110);
      expect(screen.getByTestId('galvo-field-cal-summary')).toBeTruthy();
    });

    clickTab(/3\. Export/i);
    expectExportDisabled();
  });

  it('clears stale plan data if planSheet fails after sheet dimensions change', async () => {
    const planSpy = vi.spyOn(galvoFieldCalService, 'planSheet');
    render(<GalvoFieldCalibrationDialog onClose={vi.fn()} />);

    await waitFor(() => {
      expect(screen.getByTestId('galvo-field-cal-summary')).toBeTruthy();
    });

    planSpy.mockRejectedValueOnce(new Error('invalid field dimensions'));
    fireEvent.change(screen.getByTestId('galvo-field-cal-width'), { target: { value: '175' } });

    await waitFor(() => {
      expect(screen.getByTestId('galvo-field-cal-error')).toBeTruthy();
      expect(screen.queryByTestId('galvo-field-cal-summary')).toBeNull();
    });
  });

  it('invalidates solved results when a ruler measurement or measureMode changes', async () => {
    render(<GalvoFieldCalibrationDialog onClose={vi.fn()} />);
    await solveViaRuler();

    // Changing a ruler length invalidates the solve.
    clickTab(/2\. Measure/i);
    fireEvent.change(screen.getByTestId('galvo-field-cal-ruler-top'), {
      target: { value: '89.5' },
    });

    clickTab(/3\. Export/i);
    expectExportDisabled();

    // Re-solve from ruler, then switch measureMode to Photo.
    clickTab(/2\. Measure/i);
    fireEvent.click(screen.getByTestId('galvo-field-cal-solve-ruler'));
    await waitFor(() => {
      expect(screen.getByTestId('galvo-field-cal-results')).toBeTruthy();
    });

    clickTab(/2\. Measure/i);
    fireEvent.click(screen.getByTestId('galvo-field-cal-mode-photo'));

    clickTab(/3\. Export/i);
    expectExportDisabled();
  });

  it('clears a prior solve when a new photo analysis fails', async () => {
    render(<GalvoFieldCalibrationDialog onClose={vi.fn()} />);

    await waitFor(() => {
      expect(screen.getByTestId('galvo-field-cal-summary')).toBeTruthy();
    });

    // Solve once from a photo.
    clickTab(/2\. Measure/i);
    vi.mocked(open).mockResolvedValueOnce('/tmp/cal-good.jpg');
    fireEvent.click(screen.getByTestId('galvo-field-cal-choose-photo'));
    await waitFor(() => {
      expect(screen.getByTestId('galvo-field-cal-solve-photo')).toBeTruthy();
    });
    fireEvent.click(screen.getByTestId('galvo-field-cal-solve-photo'));
    await waitFor(() => {
      expect(screen.getByTestId('galvo-field-cal-results')).toBeTruthy();
    });

    // Picking a new photo whose analysis fails must clear the prior solve.
    clickTab(/2\. Measure/i);
    vi.mocked(open).mockResolvedValueOnce('/tmp/cal-bad.jpg');
    vi.spyOn(galvoFieldCalService, 'analyzePhoto').mockRejectedValueOnce(
      new Error('could not detect dots'),
    );
    fireEvent.click(screen.getByTestId('galvo-field-cal-choose-photo'));
    await waitFor(() => {
      expect(screen.getByTestId('galvo-field-cal-error')).toBeTruthy();
    });

    clickTab(/3\. Export/i);
    expectExportDisabled();
  });

  it('disables direct Frame & Burn buttons when disconnected, rotary-active, or busy', async () => {
    render(<GalvoFieldCalibrationDialog onClose={vi.fn()} />);
    await waitFor(() => expect(screen.getByTestId('galvo-field-cal-direct-burn')).toBeTruthy());

    expect(screen.getByTestId('galvo-field-cal-safety-notice')).toBeTruthy();
    expect((screen.getByTestId('galvo-field-cal-frame-button') as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByTestId('galvo-field-cal-burn-button') as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByTestId('galvo-field-cal-machine-status').textContent).toMatch(/Connect a BSL or JCZ/i);

    cleanup();
    const rotaryProfile = makeGalvoProfile({ rotary_enabled: true });
    useMachineStore.setState({
      sessionState: 'ready',
      machineStatus: makeMachineStatus({ run_state: 'idle' }),
      runtimeControllerModel: 'jcz_lmc',
      activeProfileId: rotaryProfile.id,
      profiles: [rotaryProfile],
    });
    render(<GalvoFieldCalibrationDialog onClose={vi.fn()} />);
    await waitFor(() => expect(screen.getByTestId('galvo-field-cal-direct-burn')).toBeTruthy());
    expect((screen.getByTestId('galvo-field-cal-frame-button') as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByTestId('galvo-field-cal-burn-button') as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByTestId('galvo-field-cal-machine-status').textContent).toMatch(/rotary mode/i);
  });

  it('blocks the frame on a mixed-source profile even with the fiber selected', async () => {
    const profile = makeGalvoProfile();
    profile.galvo!.sources[1].kind = 'uv';
    useMachineStore.setState({
      sessionState: 'ready', machineStatus: makeMachineStatus({ run_state: 'idle' }),
      runtimeControllerModel: 'jcz_lmc', activeProfileId: profile.id, profiles: [profile],
    });
    render(<GalvoFieldCalibrationDialog onClose={vi.fn()} />);
    await waitFor(() => expect(screen.getByTestId('galvo-field-cal-summary')).toBeTruthy());
    expect(screen.getByText(/UV framing is disabled/)).toBeTruthy();
    const frame = screen.getByTestId('galvo-field-cal-frame-button') as HTMLButtonElement;
    expect(frame.disabled).toBe(true);
    fireEvent.click(frame);
    expect(galvoFieldCalService.frameFieldCalPattern).not.toHaveBeenCalled();
  });

  it('stops a JCZ frame that resolves after unmount', async () => {
    const profile = makeGalvoProfile();
    useMachineStore.setState({
      sessionState: 'ready', machineStatus: makeMachineStatus({ run_state: 'idle' }),
      runtimeControllerModel: 'jcz_lmc', activeProfileId: profile.id, profiles: [profile],
    });
    let confirm!: (value: ReturnType<typeof makeJobProgress>) => void;
    vi.mocked(galvoFieldCalService.frameFieldCalPattern)
      .mockImplementationOnce(() => new Promise((resolve) => { confirm = resolve; }));
    const { unmount } = render(<GalvoFieldCalibrationDialog onClose={vi.fn()} />);
    fireEvent.click(await screen.findByTestId('galvo-field-cal-frame-button'));
    unmount();
    confirm(makeJobProgress({ state: 'running', continuous_frame: { id: 'late', finishing: false } }));
    await waitFor(() => expect(machineService.cancelJob).toHaveBeenCalledExactlyOnceWith('late'));
  });

  it('clears the framing indicator and unlocks grid controls after a hardware stop', async () => {
    const profile = makeGalvoProfile();
    useMachineStore.setState({
      sessionState: 'ready', machineStatus: makeMachineStatus({ run_state: 'idle' }),
      runtimeControllerModel: 'jcz_lmc', activeProfileId: profile.id, profiles: [profile],
    });
    render(<GalvoFieldCalibrationDialog onClose={vi.fn()} />);
    const button = await screen.findByTestId('galvo-field-cal-frame-button');
    fireEvent.click(button);
    await screen.findByTestId('galvo-field-cal-framing-status');
    act(() => {
      useMachineStore.setState((s) => ({ jobLifecycleGeneration: s.jobLifecycleGeneration + 1 }));
    });
    expect(screen.queryByTestId('galvo-field-cal-framing-status')).toBeNull();
    expect((screen.getByTestId('galvo-field-cal-burn-button') as HTMLButtonElement).disabled).toBe(false);
    fireEvent.click(button);
    await screen.findByTestId('galvo-field-cal-framing-status');
    expect(galvoFieldCalService.frameFieldCalPattern).toHaveBeenCalledTimes(2);
  });

  it('frames, stops framing, burns directly when connected, and stops active framing on unmount', async () => {
    const profile = makeGalvoProfile();
    useMachineStore.setState({
      sessionState: 'ready',
      machineStatus: makeMachineStatus({ run_state: 'idle' }),
      runtimeControllerModel: 'jcz_lmc',
      activeProfileId: profile.id,
      profiles: [profile],
    });

    const { unmount } = render(<GalvoFieldCalibrationDialog onClose={vi.fn()} />);
    await waitFor(() => expect(screen.getByTestId('galvo-field-cal-summary')).toBeTruthy());

    // Multi-source picker renders because profile has 2 sources.
    expect(screen.getByTestId('galvo-field-cal-source')).toBeTruthy();

    const frameBtn = screen.getByTestId('galvo-field-cal-frame-button') as HTMLButtonElement;
    const burnBtn = screen.getByTestId('galvo-field-cal-burn-button') as HTMLButtonElement;
    expect(frameBtn.disabled).toBe(false);
    expect(burnBtn.disabled).toBe(false);

    // Start framing -> button toggles to Stop Framing, Burn disabled while framing.
    fireEvent.click(frameBtn);
    await waitFor(() => {
      expect(galvoFieldCalService.frameFieldCalPattern).toHaveBeenCalledWith(88);
      expect(screen.getByTestId('galvo-field-cal-framing-status')).toBeTruthy();
    });
    expect(burnBtn.disabled).toBe(true);

    // Only cancel the frame this dialog started.
    fireEvent.click(frameBtn);
    await waitFor(() => {
      expect(machineService.cancelJob).toHaveBeenCalledExactlyOnceWith('fc-frame-1');
      expect(screen.queryByTestId('galvo-field-cal-framing-status')).toBeNull();
    });

    // Burn grid directly.
    fireEvent.click(burnBtn);
    await waitFor(() => {
      expect(galvoFieldCalService.burnFieldCalPattern).toHaveBeenCalledWith(
        expect.objectContaining({
          sizeMm: 88,
          sourceId: 'fiber-1',
        }),
      );
      expect(screen.getByTestId('galvo-field-cal-status').textContent).toMatch(/burn started/i);
    });

    // Start framing again and unmount -> must automatically stop framing cleanly.
    vi.mocked(machineService.cancelJob).mockClear();
    fireEvent.click(frameBtn);
    await waitFor(() => expect(screen.getByTestId('galvo-field-cal-framing-status')).toBeTruthy());
    unmount();
    await waitFor(() => {
      expect(machineService.cancelJob).toHaveBeenCalledExactlyOnceWith('fc-frame-1');
    });
  });
});
