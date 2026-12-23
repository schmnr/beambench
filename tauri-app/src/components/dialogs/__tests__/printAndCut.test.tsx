import { beforeEach, describe, expect, it, vi } from 'vitest';
import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { PrintAndCutDialog } from '../PrintAndCutDialog';
import { PrintAndCutBanner } from '../../machine/PrintAndCutBanner';
import { printAndCutService, type PrintAndCutStateSnapshot } from '../../../services/printAndCutService';
import { usePrintAndCutStore } from '../../../stores/printAndCutStore';
import { useProjectStore } from '../../../stores/projectStore';
import { useMachineStore } from '../../../stores/machineStore';
import { useAppStore } from '../../../stores/appStore';
import type { Project } from '../../../types/project';

vi.mock('../../../services/printAndCutService', () => ({
  printAndCutService: {
    getState: vi.fn(),
    setTarget: vi.fn(),
    captureMachinePosition: vi.fn(),
    activate: vi.fn(),
    clear: vi.fn(),
  },
}));

function makeEmptySnapshot(): PrintAndCutStateSnapshot {
  return {
    design_target_1: null,
    design_target_2: null,
    machine_position_1: null,
    machine_position_2: null,
    mode: 'align_no_scale',
    active: false,
    alignment: null,
    preview_alignment: null,
    preview_error: null,
    preview_no_scale: null,
    preview_with_scale: null,
    preview_with_scale_error: null,
  };
}

function makeReadySnapshot(active = false): PrintAndCutStateSnapshot {
  const alignmentNoScale = {
    mode: 'align_no_scale' as const,
    design_target_1: { x: 20, y: 20 },
    design_target_2: { x: 120, y: 20 },
    machine_position_1: { x: 30, y: 25 },
    machine_position_2: { x: 132, y: 30 },
    rotation_deg: 2.81,
    scale: 1.0,
    translation_mm: { x: 10.96, y: 4.04 },
    design_distance_mm: 100,
    measured_distance_mm: 102.12,
    residual_error_mm: 2.12,
  };
  const alignmentWithScale = {
    ...alignmentNoScale,
    mode: 'align_with_scale' as const,
    scale: 1.0212,
    residual_error_mm: 0.0,
  };
  return {
    design_target_1: { x: 20, y: 20 },
    design_target_2: { x: 120, y: 20 },
    machine_position_1: { x: 30, y: 25 },
    machine_position_2: { x: 132, y: 30 },
    mode: active ? 'align_with_scale' : 'align_no_scale',
    active,
    alignment: active ? alignmentWithScale : null,
    preview_alignment: alignmentNoScale,
    preview_error: null,
    preview_no_scale: alignmentNoScale,
    preview_with_scale: alignmentWithScale,
    preview_with_scale_error: null,
  };
}

function makeTestProject(): Project {
  return {
    metadata: {
      project_id: 'proj-1',
      project_name: 'Print & Cut Test',
      created_at: '',
      modified_at: '',
      format_version: 1,
    },
    workspace: {
      bed_width_mm: 400,
      bed_height_mm: 400,
      origin: 'top_left',
    },
    layers: [],
    objects: [
      {
        id: 'mark-1',
        name: 'Target 1',
        layer_id: 'layer-1',
        visible: true,
        locked: false,
        bounds: { min: { x: 15, y: 15 }, max: { x: 25, y: 25 } },
        transform: { a: 1, b: 0, c: 0, d: 1, tx: 0, ty: 0 },
        data: {
          type: 'shape',
          kind: 'rectangle',
          width: 10,
          height: 10,
          corner_radius: 0,
        },
      },
    ],
    assets: [],
    start_from: 'absolute_coords',
    job_origin: 'center',
    dirty: false,
  } as unknown as Project;
}

describe('PrintAndCutDialog & PrintAndCutBanner', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    usePrintAndCutStore.setState({ state: null, loading: false, error: null });
    useProjectStore.setState({
      project: makeTestProject(),
      selectedObjectIds: ['mark-1'],
    });
    useMachineStore.setState({
      sessionState: 'disconnected',
      capabilities: null,
      machineStatus: null,
      activeProfileId: 'prof-1',
    });
    useAppStore.setState({
      settings: { display_unit: 'mm' } as ReturnType<typeof useAppStore.getState>['settings'],
    });
  });

  it.each(['reset', 'auto-clear'])('clears registration inputs on %s', async (action) => {
    vi.mocked(printAndCutService.getState).mockResolvedValue(makeReadySnapshot(false));
    vi.mocked(printAndCutService.clear).mockResolvedValue(makeEmptySnapshot());
    render(<PrintAndCutDialog onClose={vi.fn()} />);
    const inputs = () => screen.getAllByRole('spinbutton').map((input) => Number((input as HTMLInputElement).value));
    await waitFor(() => expect(inputs()).toEqual([20, 20, 30, 25]));
    if (action === 'reset') {
      fireEvent.click(screen.getByTestId('print-and-cut-reset-button'));
    } else {
      act(() => { usePrintAndCutStore.getState().applyState(makeEmptySnapshot()); });
    }
    await waitFor(() => expect(inputs()).toEqual([0, 0, 0, 0]));
  });

  it('keeps typed positions and the scale choice while the project is edited', async () => {
    vi.mocked(printAndCutService.getState).mockResolvedValue(makeEmptySnapshot());
    render(<PrintAndCutDialog onClose={vi.fn()} />);
    await waitFor(() => expect(usePrintAndCutStore.getState().state).not.toBeNull());
    const first = () => screen.getAllByRole('spinbutton')[0] as HTMLInputElement;
    fireEvent.change(first(), { target: { value: '42' } });
    fireEvent.blur(first());
    expect(Number(first().value)).toBe(42);
    act(() => { useProjectStore.setState({ project: makeTestProject() }); });
    expect(Number(first().value)).toBe(42);

    act(() => { usePrintAndCutStore.getState().applyState(makeReadySnapshot(false)); });
    fireEvent.click(screen.getByTestId('print-and-cut-next-button'));
    fireEvent.click(screen.getByTestId('print-and-cut-next-button'));
    fireEvent.click(screen.getByTestId('print-and-cut-mode-with-scale'));
    act(() => { usePrintAndCutStore.getState().applyState(makeReadySnapshot(false)); });
    act(() => { useProjectStore.setState({ project: makeTestProject() }); });
    expect(screen.getByTestId('print-and-cut-preview-metrics').textContent).toContain('102.12%');
  });

  it('captures selected object center in Step 1 and navigates through wizard to activate', async () => {
    const empty = makeEmptySnapshot();
    const afterTarget1 = { ...empty, design_target_1: { x: 20, y: 20 } };
    const ready = makeReadySnapshot(false);
    const active = makeReadySnapshot(true);

    vi.mocked(printAndCutService.getState).mockResolvedValue(empty);
    vi.mocked(printAndCutService.setTarget).mockResolvedValue(afterTarget1);
    vi.mocked(printAndCutService.activate).mockResolvedValue(active);

    render(<PrintAndCutDialog onClose={vi.fn()} />);

    await waitFor(() => {
      expect(screen.getByTestId('print-and-cut-step-1')).toBeTruthy();
    });

    fireEvent.click(screen.getByTestId('print-and-cut-use-selection-1'));
    await waitFor(() => {
      expect(printAndCutService.setTarget).toHaveBeenCalledWith(1, 20, 20);
    });

    // Advance to Step 2 and Step 3
    fireEvent.click(screen.getByTestId('print-and-cut-next-button'));
    expect(screen.getByTestId('print-and-cut-step-2')).toBeTruthy();

    act(() => {
      usePrintAndCutStore.getState().applyState(ready);
    });
    fireEvent.click(screen.getByTestId('print-and-cut-next-button'));
    expect(screen.getByTestId('print-and-cut-step-3')).toBeTruthy();

    // Switch to Align With Scale and activate
    fireEvent.click(screen.getByTestId('print-and-cut-mode-with-scale'));
    expect(screen.getByTestId('print-and-cut-preview-metrics').textContent).toContain('102.12%');

    fireEvent.click(screen.getByTestId('print-and-cut-activate-button'));
    await waitFor(() => {
      expect(printAndCutService.activate).toHaveBeenCalledWith('align_with_scale');
    });
    expect(screen.getByTestId('print-and-cut-dialog-active-notice')).toBeTruthy();
  });

  it('renders persistent PrintAndCutBanner only when active and resets on click', async () => {
    const active = makeReadySnapshot(true);
    const cleared = makeEmptySnapshot();
    vi.mocked(printAndCutService.getState).mockResolvedValue(active);
    vi.mocked(printAndCutService.clear).mockResolvedValue(cleared);

    render(<PrintAndCutBanner />);

    const banner = await screen.findByTestId('print-and-cut-active-banner');
    expect(banner.textContent).toContain('2.81°');
    expect(banner.textContent).toContain('102.12%');

    fireEvent.click(screen.getByTestId('print-and-cut-banner-reset'));
    await waitFor(() => {
      expect(printAndCutService.clear).toHaveBeenCalledOnce();
    });
    await waitFor(() => {
      expect(screen.queryByTestId('print-and-cut-active-banner')).toBeNull();
    });
  });
});
