import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { render, screen, fireEvent, cleanup } from '@testing-library/react';
import { ContinueJobPreviewBridge } from '../ContinueJobPreviewBridge';
import { useJobRecoveryStore } from '../../../stores/jobRecoveryStore';
import { useMachineStore } from '../../../stores/machineStore';
import type { JobContinuePlan } from '../../../types/jobRecovery';

vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn().mockReturnValue(new Promise(() => {})),
}));

globalThis.ResizeObserver = class {
  observe = vi.fn();
  unobserve = vi.fn();
  disconnect = vi.fn();
} as unknown as typeof ResizeObserver;

HTMLCanvasElement.prototype.getContext = vi.fn().mockReturnValue(null) as never;

function plan(): JobContinuePlan {
  const path = (sequence: number) => ({
    points: [{ x: 0, y: 0 }, { x: 10, y: 0 }],
    closed: false,
    power_percent: 50,
    speed_mm_min: 60,
    sequence,
  });
  return {
    preview: {
      plan_id: 'frozen',
      revision_hash: 'r',
      bounds: { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } },
      layers: [{ layer_id: 'l', vector_paths: [path(1), path(2)], raster_regions: [] }],
      travel_moves: [],
      frame: null,
      stats: {
        total_distance_mm: 20,
        travel_distance_mm: 0,
        burn_distance_mm: 20,
        estimated_duration_secs: 20,
        segment_count: 2,
        raster_line_count: 0,
      },
      warnings: [],
      failed_entries: [],
    },
    restart_points: [
      { line: 1, sequence: 1, fraction: 0 },
      { line: 5, sequence: 2, fraction: 0.5 },
    ],
    suggested: 1,
  };
}

describe('ContinueJobPreviewBridge', () => {
  beforeEach(() => {
    vi.spyOn(window, 'requestAnimationFrame').mockImplementation(() => 1);
    vi.spyOn(window, 'cancelAnimationFrame').mockImplementation(() => undefined);
  });
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    useJobRecoveryStore.setState({ phase: 'idle', plan: null, selected: 0, summary: null });
    useMachineStore.setState({ jobProgress: null });
  });

  it('renders nothing unless choosing', () => {
    const { container } = render(<ContinueJobPreviewBridge />);
    expect(container.innerHTML).toBe('');
    expect(screen.queryByTestId('preview-window')).toBeNull();
  });

  it('opens at the suggested restart point and closing it calls cancelChoosing', () => {
    const cancelChoosing = vi.fn();
    useJobRecoveryStore.setState({ phase: 'choosing', plan: plan(), selected: 1, cancelChoosing });
    render(<ContinueJobPreviewBridge />);
    expect(screen.getByText('Playback: 0:15 / 0:20')).toBeDefined();
    fireEvent.click(screen.getByLabelText('Close'));
    expect(cancelChoosing).toHaveBeenCalledTimes(1);
  });

  it('Escape calls cancelChoosing', () => {
    const cancelChoosing = vi.fn();
    useJobRecoveryStore.setState({ phase: 'choosing', plan: plan(), selected: 1, cancelChoosing });
    render(<ContinueJobPreviewBridge />);
    fireEvent.keyDown(document, { key: 'Escape' });
    expect(cancelChoosing).toHaveBeenCalled();
  });

  it('disables Start Here and ignores close while starting', () => {
    const cancelChoosing = vi.fn();
    useJobRecoveryStore.setState({ phase: 'starting', plan: plan(), selected: 1, cancelChoosing });
    render(<ContinueJobPreviewBridge />);
    expect((screen.getByRole('button', { name: 'Start Here' }) as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByLabelText('Close') as HTMLButtonElement).disabled).toBe(true);
    fireEvent.click(screen.getByLabelText('Close'));
    expect(cancelChoosing).not.toHaveBeenCalled();
  });
  it('Frame calls frameRemaining', () => {
    const frameRemaining = vi.fn().mockResolvedValue(undefined);
    useJobRecoveryStore.setState({ phase: 'choosing', plan: plan(), selected: 1, frameRemaining });
    render(<ContinueJobPreviewBridge />);
    fireEvent.click(screen.getByRole('button', { name: 'Frame' }));
    expect(frameRemaining).toHaveBeenCalledTimes(1);
  });

  it('shows the project name as title, the notice and the restart marker', () => {
    useJobRecoveryStore.setState({
      phase: 'choosing',
      plan: plan(),
      selected: 1,
      summary: { project_name: 'Coaster' } as never,
    });
    render(<ContinueJobPreviewBridge />);
    expect(screen.getByRole('dialog', { name: 'Coaster' })).toBeDefined();
    expect(screen.getByText("Check that the material hasn't moved.")).toBeDefined();
    expect(screen.getByTestId('continue-restart-marker')).toBeDefined();
  });

  it('Start Here calls startHere, and scrubbing sends the snapped restart point to select', () => {
    const startHere = vi.fn().mockResolvedValue(undefined);
    const select = vi.fn();
    useJobRecoveryStore.setState({ phase: 'choosing', plan: plan(), selected: 1, startHere, select });
    render(<ContinueJobPreviewBridge />);
    const startButton = screen.getByRole('button', { name: 'Start Here' }) as HTMLButtonElement;
    expect(startButton.disabled).toBe(false);
    fireEvent.click(startButton);
    expect(startHere).toHaveBeenCalledTimes(1);
    const slider = screen.getByRole('slider');
    fireEvent.change(slider, { target: { value: '3' } });
    expect(select).toHaveBeenLastCalledWith(0);
    fireEvent.change(slider, { target: { value: '19' } });
    expect(select).toHaveBeenLastCalledWith(1);
  });

  it('Escape is ignored while starting', () => {
    const cancelChoosing = vi.fn();
    useJobRecoveryStore.setState({ phase: 'starting', plan: plan(), selected: 1, cancelChoosing });
    render(<ContinueJobPreviewBridge />);
    fireEvent.keyDown(document, { key: 'Escape' });
    expect(cancelChoosing).not.toHaveBeenCalled();
  });

  it('disables Start Here while a frame is running', () => {
    useMachineStore.setState({ jobProgress: { state: 'running' } as never });
    useJobRecoveryStore.setState({ phase: 'choosing', plan: plan(), selected: 1 });
    render(<ContinueJobPreviewBridge />);
    expect((screen.getByRole('button', { name: 'Start Here' }) as HTMLButtonElement).disabled).toBe(true);
  });
});
