import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { clearCanvasViewportSize, setCanvasViewportSize } from '../../canvas/canvasViewportRegistry';
import { previewService } from '../../services/previewService';
import { usePreviewStore } from '../../stores/previewStore';
import { useProjectStore } from '../../stores/projectStore';
import { useUiStore } from '../../stores/uiStore';
import { makeProject, makeProjectObject, makeTransformLocks } from '../../test-utils/projectFixtures';
import { planArtworkRecovery } from '../../utils/artworkBoundsRecovery';
import { ArtworkBoundsDialog } from './ArtworkBoundsDialog';

const updateObjectBoundsBatch = useProjectStore.getState().updateObjectBoundsBatch;
const box = (x: number, y: number, w: number, h: number) => ({
  min: { x, y }, max: { x: x + w, y: y + h },
});

function groupedProject() {
  return makeProject({
    workspace: { bed_width_mm: 100, bed_height_mm: 80, origin: 'bottom_left' },
    objects: [
      makeProjectObject({ id: 'outer', data: { type: 'group', children: ['inner', 'b'] } }),
      makeProjectObject({ id: 'inner', data: { type: 'group', children: ['a'] } }),
      makeProjectObject({ id: 'a', name: 'Petal', bounds: box(900, 400, 20, 40) }),
      makeProjectObject({ id: 'b', bounds: box(1060, 480, 40, 20) }),
      makeProjectObject({ id: 'other' }),
    ],
  });
}

async function open(project = groupedProject()) {
  const edit = vi.fn<typeof updateObjectBoundsBatch>().mockResolvedValue(undefined);
  useProjectStore.setState({ project, selectedObjectIds: [], updateObjectBoundsBatch: edit });
  vi.spyOn(previewService, 'generatePreview').mockRejectedValue({
    details: { kind: 'bounds_exceeded', violation: {
      axis: 'x', boundary: 'max', amount_mm: 820, source_object_id: 'a',
    } },
  });
  setCanvasViewportSize({ width: 800, height: 600 });
  await expect(usePreviewStore.getState().generatePreview()).resolves.toBe(false);
  render(<ArtworkBoundsDialog />);
  expect(screen.getByText(/Petal.*820 mm/)).toBeTruthy();
  return edit;
}

afterEach(() => {
  cleanup();
  clearCanvasViewportSize();
  usePreviewStore.getState().clearPreview();
  useProjectStore.setState({ updateObjectBoundsBatch });
  vi.restoreAllMocks();
});

describe('workspace bounds recovery', () => {
  it('fits the entire nested group in one edit regardless of stale group frames', async () => {
    const edit = await open();
    expect(screen.getByText('Whole group')).toBeTruthy();
    expect(screen.queryByText('Move inside')).toBeNull();
    fireEvent.click(screen.getByText('Scale to fit'));
    expect(edit).toHaveBeenCalledOnce();
    expect(edit.mock.calls[0][0]).toEqual(expect.arrayContaining([
      { id: 'a', bounds: box(0, 15, 10, 20) },
      { id: 'b', bounds: box(80, 55, 20, 10) },
    ]));
    expect(edit.mock.calls[0][0]).toHaveLength(2);
    expect(useProjectStore.getState().selectedObjectIds).toEqual(['outer']);
    expect(previewService.generatePreview).toHaveBeenCalledOnce();
  });

  it('shows the group without changing any geometry', async () => {
    const edit = await open();
    fireEvent.click(screen.getByText('Show artwork'));
    expect(useUiStore.getState().viewportOffset).toEqual({ x: 1000, y: 450 });
    expect(useProjectStore.getState().selectedObjectIds).toEqual(['outer']);
    expect(edit).not.toHaveBeenCalled();
  });

  it('moves an object the minimum distance without resizing it', async () => {
    const edit = await open(makeProject({
      objects: [makeProjectObject({ id: 'a', name: 'Petal', bounds: box(1200, 30, 20, 40) })],
    }));
    expect(screen.queryByText('Scale to fit')).toBeNull();
    fireEvent.click(screen.getByText('Move inside'));
    expect(edit).toHaveBeenCalledWith([{ id: 'a', bounds: box(380, 30, 20, 40) }]);
  });

  it('never partially fits a group with a locked sibling, and Cancel leaves selection alone', async () => {
    const project = groupedProject();
    project.objects[3].transform_locks = makeTransformLocks({ size_enabled: false });
    const edit = await open(project);
    expect(screen.queryByText('Scale to fit')).toBeNull();
    fireEvent.click(screen.getByText('Cancel'));
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(useProjectStore.getState().selectedObjectIds).toEqual([]);
    expect(edit).not.toHaveBeenCalled();
  });

  it('fits rotated, translated artwork using its displayed footprint', () => {
    const object = makeProjectObject({
      bounds: box(500, 20, 200, 800),
      transform: { a: 0, b: 1, c: -1, d: 0, tx: 10, ty: -10 },
    });
    const plan = planArtworkRecovery(makeProject({ objects: [object] }), object.id);
    expect(plan?.entries?.[0].bounds).toEqual(box(140, 10, 100, 400));
  });
});
