import { beforeEach, describe, expect, it, vi } from 'vitest';
import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { PinPointPositioningDialog } from '../PinPointPositioningDialog';
import { pinPointService } from '../../../services/pinPointService';
import { useAppStore } from '../../../stores/appStore';
import { useMachineStore } from '../../../stores/machineStore';
import { useProjectStore } from '../../../stores/projectStore';
import type { Project } from '../../../types/project';

vi.mock('../../../services/pinPointService', () => ({
  pinPointService: {
    capturePosition: vi.fn(),
    applyBoundary: vi.fn(),
  },
}));

function makeTestProject(origin: 'top_left' | 'bottom_left' | 'top_right' = 'top_left'): Project {
  return {
    metadata: {
      project_id: 'proj-pin-1',
      project_name: 'Pin-Point Test',
      created_at: '',
      modified_at: '',
      format_version: 1,
    },
    workspace: {
      bed_width_mm: 400,
      bed_height_mm: 300,
      origin,
    },
    layers: [],
    objects: [],
    assets: [],
    start_from: 'absolute_coords',
    job_origin: 'center',
    dirty: false,
  } as unknown as Project;
}

describe('PinPointPositioningDialog', () => {
  const loadProjectMock = vi.fn().mockResolvedValue(undefined);

  beforeEach(() => {
    vi.clearAllMocks();
    useProjectStore.setState({
      project: makeTestProject('top_left'),
      selectedObjectIds: [],
      loadProject: loadProjectMock,
    });
    useMachineStore.setState({
      sessionState: 'disconnected',
      capabilities: null,
      machineStatus: null,
      activeProfileId: 'prof-1',
      profiles: [],
    });
    useAppStore.setState({
      settings: { display_unit: 'mm' } as ReturnType<typeof useAppStore.getState>['settings'],
    });
  });

  it.each(['project', 'profile', 'bed'])('drops stale Pin-Point data after a %s change', async (change) => {
    vi.mocked(pinPointService.capturePosition).mockResolvedValueOnce({ x_mm: 5, y_mm: 8, source: 'manual' });
    render(<PinPointPositioningDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('pin-point-add-manual'));
    await screen.findByTestId('pin-point-row-0');
    act(() => {
      if (change === 'profile') useMachineStore.setState({ activeProfileId: 'prof-2' });
      else {
        const project = makeTestProject();
        if (change === 'project') project.metadata.project_id = 'new';
        else project.workspace.bed_width_mm = 200;
        useProjectStore.setState({ project });
      }
    });
    expect(screen.queryByTestId('pin-point-row-0')).toBeNull();
  });

  it('captures 2 rectangle corners, shows bbox preview, and places locked outline', async () => {
    const onClose = vi.fn();
    useMachineStore.setState({
      sessionState: 'ready',
      capabilities: { reports_absolute_position: true } as ReturnType<typeof useMachineStore.getState>['capabilities'],
      machineStatus: {
        state: 'Idle',
        work_position: { x: 20, y: 30, z: 0 },
        machine_position: { x: 20, y: 30, z: 0 },
      } as unknown as ReturnType<typeof useMachineStore.getState>['machineStatus'],
    });

    vi.mocked(pinPointService.capturePosition)
      .mockResolvedValueOnce({ x_mm: 20, y_mm: 30, source: 'live' })
      .mockResolvedValueOnce({ x_mm: 170, y_mm: 130, source: 'live' });
    vi.mocked(pinPointService.applyBoundary).mockResolvedValue({
      object_id: 'obj-guide-1',
      layer_id: 'layer-tool-1',
      created_layer: true,
      mode: 'rectangle',
      point_count: 2,
      locked: true,
      bounds: { x_mm: 20, y_mm: 30, width_mm: 150, height_mm: 100 },
    });

    render(<PinPointPositioningDialog onClose={onClose} />);

    // Place button disabled until 2 valid corners exist
    expect((screen.getByTestId('pin-point-place-button') as HTMLButtonElement).disabled).toBe(true);
    // Lock checkbox checked by default
    expect((screen.getByTestId('pin-point-lock-checkbox') as HTMLInputElement).checked).toBe(true);

    fireEvent.click(screen.getByTestId('pin-point-capture-live'));
    await waitFor(() => {
      expect(screen.getByTestId('pin-point-row-0')).toBeTruthy();
    });
    expect((screen.getByTestId('pin-point-place-button') as HTMLButtonElement).disabled).toBe(true);

    fireEvent.click(screen.getByTestId('pin-point-capture-live'));
    await waitFor(() => {
      expect(screen.getByTestId('pin-point-row-1')).toBeTruthy();
    });

    expect(screen.getByTestId('pin-point-preview-rect')).toBeTruthy();
    expect(screen.getByTestId('pin-point-preview-bbox').textContent).toContain('150');
    expect(screen.getByTestId('pin-point-preview-bbox').textContent).toContain('100');
    expect((screen.getByTestId('pin-point-place-button') as HTMLButtonElement).disabled).toBe(false);

    fireEvent.click(screen.getByTestId('pin-point-place-button'));
    await waitFor(() => {
      expect(pinPointService.applyBoundary).toHaveBeenCalledWith(
        'rectangle',
        [[20, 30], [170, 130]],
        null,
        true,
      );
    });
    expect(loadProjectMock).toHaveBeenCalledWith({ invalidatePreview: true });
    expect(onClose).toHaveBeenCalledOnce();
  });

  it('supports polygon mode with manual entry, remove, unlock toggle, and clear', async () => {
    const onClose = vi.fn();
    vi.mocked(pinPointService.capturePosition)
      .mockResolvedValueOnce({ x_mm: 10, y_mm: 10, source: 'manual' })
      .mockResolvedValueOnce({ x_mm: 110, y_mm: 10, source: 'manual' })
      .mockResolvedValueOnce({ x_mm: 60, y_mm: 90, source: 'manual' });
    vi.mocked(pinPointService.applyBoundary).mockResolvedValue({
      object_id: 'obj-poly-1',
      layer_id: 'layer-tool-1',
      created_layer: false,
      mode: 'polygon',
      point_count: 3,
      locked: false,
      bounds: { x_mm: 10, y_mm: 10, width_mm: 100, height_mm: 80 },
    });

    render(<PinPointPositioningDialog onClose={onClose} />);

    // Live capture disabled when disconnected
    expect((screen.getByTestId('pin-point-capture-live') as HTMLButtonElement).disabled).toBe(true);

    // Switch to polygon mode
    fireEvent.click(screen.getByTestId('pin-point-mode-polygon'));

    // Add 3 manual points
    fireEvent.click(screen.getByTestId('pin-point-add-manual'));
    await waitFor(() => expect(screen.getByTestId('pin-point-row-0')).toBeTruthy());

    fireEvent.click(screen.getByTestId('pin-point-add-manual'));
    await waitFor(() => expect(screen.getByTestId('pin-point-row-1')).toBeTruthy());
    // Still disabled with only 2 polygon vertices
    expect((screen.getByTestId('pin-point-place-button') as HTMLButtonElement).disabled).toBe(true);

    fireEvent.click(screen.getByTestId('pin-point-add-manual'));
    await waitFor(() => expect(screen.getByTestId('pin-point-row-2')).toBeTruthy());

    expect(screen.getByTestId('pin-point-preview-polygon')).toBeTruthy();
    expect((screen.getByTestId('pin-point-place-button') as HTMLButtonElement).disabled).toBe(false);

    // Uncheck lock boundary checkbox
    fireEvent.click(screen.getByTestId('pin-point-lock-checkbox'));
    expect((screen.getByTestId('pin-point-lock-checkbox') as HTMLInputElement).checked).toBe(false);

    fireEvent.click(screen.getByTestId('pin-point-place-button'));
    await waitFor(() => {
      expect(pinPointService.applyBoundary).toHaveBeenCalledWith(
        'polygon',
        [[10, 10], [110, 10], [60, 90]],
        null,
        false,
      );
    });
    expect(onClose).toHaveBeenCalledOnce();
  });

  it('rejects collinear polygon points and allows removing or clearing points', async () => {
    vi.mocked(pinPointService.capturePosition)
      .mockResolvedValueOnce({ x_mm: 10, y_mm: 10, source: 'manual' })
      .mockResolvedValueOnce({ x_mm: 50, y_mm: 50, source: 'manual' })
      .mockResolvedValueOnce({ x_mm: 90, y_mm: 90, source: 'manual' });

    render(<PinPointPositioningDialog onClose={vi.fn()} />);
    fireEvent.click(screen.getByTestId('pin-point-mode-polygon'));

    for (let i = 0; i < 3; i += 1) {
      fireEvent.click(screen.getByTestId('pin-point-add-manual'));
      await waitFor(() => expect(screen.getByTestId(`pin-point-row-${i}`)).toBeTruthy());
    }

    // Collinear points -> zero area -> Place stays disabled
    expect((screen.getByTestId('pin-point-place-button') as HTMLButtonElement).disabled).toBe(true);

    // Remove one point
    fireEvent.click(screen.getByTestId('pin-point-remove-1'));
    expect(screen.queryByTestId('pin-point-row-2')).toBeNull();

    // Clear all points
    fireEvent.click(screen.getByTestId('pin-point-clear-button'));
    expect(screen.getByTestId('pin-point-empty-list')).toBeTruthy();
  });
});
