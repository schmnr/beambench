import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { Canvas } from '../Canvas';
import { getToolInstances } from '../../layout/CreationToolbar';
import { makeLayer, makeProject, makeProjectObject, makeTextObjectData } from '../../../test-utils/projectFixtures';
import { useCameraStore } from '../../../stores/cameraStore';
import { useUiStore } from '../../../stores/uiStore';
import { useProjectStore } from '../../../stores/projectStore';
import { beginNewDocument } from '../../../stores/documentGeneration';
import { vectorService } from '../../../services/vectorService';
import { NodeTool } from '../../../canvas/tools/NodeTool';

vi.mock('../../../hooks/useCanvasSize', () => ({ useCanvasSize: () => ({ width: 800, height: 600 }) }));
vi.mock('../../../canvas/CanvasRenderer', () => ({
  CanvasRenderer: class {
    invalidateBaseScene() {}
    renderBaseScene() {}
    renderToolOverlay() {}
    setRenderCallback() {}
    ensureCameraOverlayImage() {}
    clearPreviewBitmapCache() {}
    clearImageCache() {}
    clearImageLoadError() {}
    ensureImage() {}
    dispose() {}
  },
}));
vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn().mockResolvedValue(null), convertFileSrc: (path: string) => path }));

const initialCamera = useCameraStore.getState();
const initialUi = useUiStore.getState();
const initialProject = useProjectStore.getState();
let frames: Map<number, FrameRequestCallback>;
let frameId: number;
function flush() {
  act(() => {
    const queued = [...frames.values()];
    frames.clear();
    queued.forEach((callback) => callback(performance.now()));
  });
}
function pointer(target: Element, type: string, values: Record<string, number>) {
  const event = new MouseEvent(type, { bubbles: true, ...values });
  Object.defineProperty(event, 'pointerId', { value: values.pointerId ?? 1 });
  fireEvent(target, event);
}

beforeEach(() => {
  frames = new Map(); frameId = 0;
  vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) => { frames.set(++frameId, callback); return frameId; });
  vi.stubGlobal('cancelAnimationFrame', (id: number) => { frames.delete(id); });
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(new Proxy({}, { get: () => vi.fn() }) as CanvasRenderingContext2D);
  HTMLCanvasElement.prototype.setPointerCapture = vi.fn();
  HTMLCanvasElement.prototype.hasPointerCapture = vi.fn().mockReturnValue(false);
  HTMLCanvasElement.prototype.releasePointerCapture = vi.fn();
  useUiStore.setState({ activeTool: 'node', workspaceMode: 'design', viewportOffset: { x: 0, y: 0 } });
  useProjectStore.setState({ project: null, selectedObjectIds: [] });
});
afterEach(() => {
  cleanup(); vi.restoreAllMocks(); vi.unstubAllGlobals();
  useCameraStore.setState(initialCamera, true);
  useUiStore.setState(initialUi, true); useProjectStore.setState(initialProject, true);
});

it('a press on the canvas puts away the outline left by a saved pattern line-up', () => {
  useProjectStore.setState({ project: makeProject() });
  useCameraStore.setState({
    measuredArea: [10, 10, 100, 80], measuredAreaField: null, measuredAreaLingers: true,
    refreshOverlayState: vi.fn(),
  });
  const { container } = render(<Canvas />);
  const overlay = container.querySelectorAll('canvas')[1];
  pointer(overlay, 'pointerdown', { button: 0, buttons: 1, clientX: 400, clientY: 300 });
  expect(useCameraStore.getState().measuredArea).toBeNull();
});

it.each(['cancel', 'release', 'click'])('drags a bed-aligned camera image through %s', (end) => {
  const commitDraftOverlayTransform = vi.fn().mockResolvedValue(undefined);
  useCameraStore.setState({ commitDraftOverlayTransform });
  const transform = { scale: 1, rotation_deg: 0, translation_x: 0, translation_y: 0 };
  const frame = { handle_id: 'frame', file_path: '/camera.png', width_px: 170, height_px: 170, media_type: 'image/png', captured_at: '' };
  const alignment = { centered_bed_mm: [170, 170] as [number, number], transform, quality_score: 1, rmse_mm: 0, solved_at: '' };
  useProjectStore.setState({ project: makeProject({ workspace: { bed_width_mm: 400, bed_height_mm: 300, origin: 'bottom_left' } }) });
  useCameraStore.setState({
    alignment, overlayState: { selected_camera_id: 'bsl', frame, alignment, calibration: null, overlay_ready: true },
    overlayVisible: true, overlayAdjustMode: true, refreshOverlayState: vi.fn(),
  });
  const { container } = render(<Canvas />);
  act(() => useUiStore.setState({ viewportOffset: { x: 200, y: 150 }, zoom: 100 }));
  const overlay = container.querySelectorAll('canvas')[1];
  pointer(overlay, 'pointerdown', { button: 0, buttons: 1, clientX: 400, clientY: 300 });
  if (end === 'click') {
    pointer(overlay, 'pointerup', { button: 0, buttons: 0, clientX: 400, clientY: 300 });
    expect(commitDraftOverlayTransform).not.toHaveBeenCalled();
    expect(useCameraStore.getState().overlayDraftDirty).toBe(false);
    return;
  }
  pointer(overlay, 'pointermove', { buttons: 1, clientX: 420, clientY: 310 });
  flush();
  expect(useCameraStore.getState().draftOverlayTransform).toEqual({ ...transform, translation_x: 10, translation_y: 5 });
  if (end === 'release') {
    pointer(overlay, 'pointerup', { button: 0, buttons: 0, clientX: 440, clientY: 330 });
    expect(useCameraStore.getState().draftOverlayTransform).toEqual({ ...transform, translation_x: 20, translation_y: 15 });
    expect(commitDraftOverlayTransform).toHaveBeenCalledOnce();
    return;
  }
  pointer(overlay, 'pointercancel', { button: 0, buttons: 0, clientX: 420, clientY: 310 });
  expect(commitDraftOverlayTransform).not.toHaveBeenCalled();
  expect(useCameraStore.getState().draftOverlayTransform).toEqual(transform);
  expect(useCameraStore.getState().overlayDraftDirty).toBe(false);
});

describe('Scrolling over the canvas', () => {
  function scroll(event: Record<string, number | boolean>) {
    const { container } = render(<Canvas />);
    act(() => useUiStore.setState({ viewportOffset: { x: 0, y: 0 }, zoom: 100 }));
    fireEvent.wheel(container.querySelectorAll('canvas')[1], { clientX: 400, clientY: 300, ...event });
    return useUiStore.getState();
  }

  it('sideways slides the view and does not zoom', () => {
    const { zoom, viewportOffset } = scroll({ deltaX: 40, deltaY: 3 });
    expect(zoom).toBe(100);
    expect(viewportOffset.x).toBeGreaterThan(0);
    expect(viewportOffset.y).toBe(0);
  });

  it('up and down still zooms', () => {
    expect(scroll({ deltaX: 3, deltaY: -40 }).zoom).toBeGreaterThan(100);
    cleanup();
    expect(scroll({ deltaX: 3, deltaY: 40 }).zoom).toBeLessThan(100);
  });

  it('a pinch zooms, and one without movement leaves the view alone', () => {
    expect(scroll({ deltaX: 5, deltaY: -4, ctrlKey: true }).zoom).toBeGreaterThan(100);
    cleanup();
    expect(scroll({ deltaX: 5, deltaY: 0, ctrlKey: true }).zoom).toBe(100);
  });
});

describe('Double-clicking a canvas image', () => {
  async function doubleClickImage(locked = false) {
    const image = makeProjectObject({
      id: 'image', z_index: 1, locked,
      data: { type: 'raster_image', asset_key: 'photo', original_width_px: 100, original_height_px: 100 },
    });
    const behind = makeProjectObject({ id: 'behind', data: image.data });
    useProjectStore.setState({
      project: makeProject({ objects: [behind, image], layers: [makeLayer({ operation: 'image' })] }),
      selectedLayerId: null,
      loadAssetData: vi.fn().mockResolvedValue('blob:photo'),
    });
    useUiStore.setState({ activeTool: 'select', sidePanelsVisible: false });
    const { container } = render(<Canvas />);
    act(() => useUiStore.setState({ viewportOffset: { x: 0, y: 0 }, zoom: 100 }));
    const overlay = container.querySelectorAll('canvas')[1];
    await act(async () => {
      fireEvent.doubleClick(overlay, { clientX: 410, clientY: 310 });
    });
    return image;
  }

  it('opens Adjust Image for the clicked image without revealing the sidebar', async () => {
    const image = await doubleClickImage();
    expect(screen.getByTestId('adjust-image-dialog')).toBeDefined();
    expect(useProjectStore.getState().selectedObjectIds).toEqual([image.id]);
    expect(useProjectStore.getState().selectedLayerId).toBe(image.layer_id);
    expect(useUiStore.getState().sidePanelsVisible).toBe(false);
    expect(useUiStore.getState().panelLayout.zones['top-right'].activeTab).toBe('cuts_layers');
  });

  it('does not open an image underneath a locked image', async () => {
    await doubleClickImage(true);
    expect(screen.queryByTestId('adjust-image-dialog')).toBeNull();
  });

  it('does not open Adjust Image in Run', async () => {
    useUiStore.setState({ workspaceMode: 'run' });
    await doubleClickImage();
    expect(screen.queryByTestId('adjust-image-dialog')).toBeNull();
  });
});

describe('Clicking an object on another layer', () => {
  it('switches the active layer to the clicked object so Cuts / Layers follows canvas selection', () => {
    const blackLayer = makeLayer({ id: 'black', operation: 'image', color_tag: '#000000' });
    const greenLayer = makeLayer({ id: 'green', operation: 'image', color_tag: '#00ff00' });
    const blackImage = makeProjectObject({
      id: 'img-black',
      layer_id: 'black',
      bounds: { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } },
      data: { type: 'raster_image', asset_key: 'photo', original_width_px: 100, original_height_px: 100 },
    });
    const greenImage = makeProjectObject({
      id: 'img-green',
      layer_id: 'green',
      bounds: { min: { x: 20, y: 0 }, max: { x: 30, y: 10 } },
      data: { type: 'raster_image', asset_key: 'photo', original_width_px: 100, original_height_px: 100 },
    });
    useProjectStore.setState({
      project: makeProject({ layers: [blackLayer, greenLayer], objects: [blackImage, greenImage] }),
      selectedLayerId: 'black',
      selectedObjectIds: ['img-black'],
      loadAssetData: vi.fn().mockResolvedValue('blob:photo'),
    });
    useUiStore.setState({ activeTool: 'select' });
    const { container } = render(<Canvas />);
    act(() => useUiStore.setState({ viewportOffset: { x: 0, y: 0 }, zoom: 100 }));
    const overlay = container.querySelectorAll('canvas')[1];

    // At zoom=100 (2 px/mm) with origin at (400, 300), world (25, 5) is at (450, 310).
    pointer(overlay, 'pointerdown', { button: 0, buttons: 1, clientX: 450, clientY: 310 });
    pointer(overlay, 'pointerup', { button: 0, buttons: 0, clientX: 450, clientY: 310 });

    expect(useProjectStore.getState().selectedObjectIds).toEqual(['img-green']);
    expect(useProjectStore.getState().selectedLayerId).toBe('green');

    // Clicking back to the black image at world (5, 5) -> (410, 310) switches back to black.
    pointer(overlay, 'pointerdown', { button: 0, buttons: 1, clientX: 410, clientY: 310 });
    pointer(overlay, 'pointerup', { button: 0, buttons: 0, clientX: 410, clientY: 310 });

    expect(useProjectStore.getState().selectedObjectIds).toEqual(['img-black']);
    expect(useProjectStore.getState().selectedLayerId).toBe('black');
  });
});

describe('Canvas interrupted gestures', () => {
  it.each(['pointercancel', 'lostpointercapture', 'blur'])('ends panning on %s', (end) => {
    const { container } = render(<Canvas />);
    const overlay = container.querySelectorAll('canvas')[1];
    pointer(overlay, 'pointerdown', { button: 1, buttons: 4, clientX: 100, clientY: 100 });
    pointer(overlay, 'pointermove', { buttons: 4, clientX: 140, clientY: 120 });
    flush();
    const moved = useUiStore.getState().viewportOffset;
    expect(moved).not.toEqual({ x: 0, y: 0 });
    if (end === 'blur') fireEvent(window, new Event('blur')); else pointer(overlay, end, {});
    pointer(overlay, 'pointermove', { buttons: 0, clientX: 180, clientY: 140 });
    flush();
    expect(useUiStore.getState().viewportOffset).toEqual(moved);
  });

  it('clears a lost Space key-up on blur and cancels the owning node tool', () => {
    const down = vi.spyOn(NodeTool.prototype, 'onMouseDown').mockImplementation(() => {});
    const reset = vi.spyOn(NodeTool.prototype, 'reset');
    const { container } = render(<Canvas />);
    const overlay = container.querySelectorAll('canvas')[1];
    fireEvent.keyDown(window, { code: 'Space' });
    fireEvent(window, new Event('blur'));
    pointer(overlay, 'pointerdown', { button: 0, buttons: 1, clientX: 100, clientY: 100 });
    expect(down).toHaveBeenCalledOnce();
    reset.mockClear();
    // The OS reports no held button after a missed release outside the window.
    pointer(overlay, 'pointermove', { buttons: 0, clientX: 140, clientY: 120 });
    expect(reset).toHaveBeenCalledOnce();
  });
});

describe('canvas drags', () => {
  async function setup(activeTool: 'select' | 'node' | 'two_point_rotate_scale' | 'rect' | 'ellipse' | 'polygon' | 'star', selected: boolean) {
    const obj = makeProjectObject({ id: 'gesture-obj', layer_id: 'layer1', bounds: { min: { x: 10, y: 10 }, max: { x: 20, y: 20 } }, data: { type: 'shape', kind: 'rectangle', width: 10, height: 10, corner_radius: 0 } });
    useProjectStore.setState({ project: makeProject({ objects: [obj], layers: [makeLayer({ id: 'layer1' })] }), selectedObjectIds: selected ? [obj.id] : [] });
    useUiStore.setState({ activeTool, zoom: 100, gridVisible: false, snapToGrid: false, snapToObjects: false });
    const { container } = render(<Canvas />);
    act(() => useUiStore.setState({ viewportOffset: { x: 0, y: 0 }, zoom: 100 }));
    return { obj, overlay: container.querySelectorAll('canvas')[1] };
  }

  it.each([
    ['no move event', null],
    ['one queued move', 470],
    ['a move short of the release', 450],
  ] as const)('moves the full distance from press to release with %s', async (_, moveX) => {
    const updateObjectBoundsBatch = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ updateObjectBoundsBatch });
    const { obj, overlay } = await setup('select', false);
    pointer(overlay, 'pointerdown', { button: 0, buttons: 1, clientX: 430, clientY: 330 });
    if (moveX) pointer(overlay, 'pointermove', { buttons: 1, clientX: moveX, clientY: 330 });
    pointer(overlay, 'pointerup', { button: 0, buttons: 0, clientX: 470, clientY: 330 });
    flush();
    expect(updateObjectBoundsBatch).toHaveBeenCalledExactlyOnceWith([
      { id: obj.id, bounds: { min: { x: 30, y: 10 }, max: { x: 40, y: 20 } } },
    ]);
  });

  it('keeps the previewed move when a project refresh arrives just before release', async () => {
    const updateObjectBoundsBatch = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ updateObjectBoundsBatch });
    const { obj, overlay } = await setup('select', true);
    const project = structuredClone(useProjectStore.getState().project);
    pointer(overlay, 'pointerdown', { button: 0, buttons: 1, clientX: 430, clientY: 330 });
    pointer(overlay, 'pointermove', { buttons: 1, clientX: 470, clientY: 330 });
    flush();
    expect(obj.bounds.min.x).toBe(30);
    act(() => useProjectStore.setState({ project }));
    pointer(overlay, 'pointerup', { button: 0, buttons: 0, clientX: 470, clientY: 330 });
    expect(updateObjectBoundsBatch).toHaveBeenCalledExactlyOnceWith([{ id: obj.id, bounds: obj.bounds }]);
  });

  it('retains intermediate lasso points when every move arrives before a frame', async () => {
    vi.spyOn(vectorService, 'getEditablePath').mockResolvedValue([{
      closed: true,
      nodes: [[10, 10], [20, 10], [20, 20], [10, 20]].map(([x, y], command_idx) => ({
        id: { subpath_idx: 0, command_idx }, position: { x, y },
        handle_in: null, handle_out: null, node_type: 'corner',
      })),
    }]);
    const { overlay } = await setup('node', true);
    await act(async () => {});
    pointer(overlay, 'pointerdown', { button: 0, buttons: 1, clientX: 410, clientY: 310 });
    pointer(overlay, 'pointermove', { buttons: 1, clientX: 450, clientY: 310 });
    pointer(overlay, 'pointermove', { buttons: 1, clientX: 450, clientY: 350 });
    pointer(overlay, 'pointerup', { button: 0, buttons: 0, clientX: 410, clientY: 350 });
    const tool = getToolInstances().node as NodeTool;
    const overlayState = tool.getOverlay();
    if (overlayState.type !== 'node-edit') throw new Error('Expected node editing');
    expect(overlayState.selectedTargets).toHaveLength(4);
  });

  it.each([false, true])('uses the release corner for box selection (partial move %s)', async (preview) => {
    const { overlay, obj } = await setup('select', false);
    pointer(overlay, 'pointerdown', { button: 0, buttons: 1, clientX: 410, clientY: 310 });
    if (preview) pointer(overlay, 'pointermove', { buttons: 1, clientX: 430, clientY: 330 });
    pointer(overlay, 'pointerup', { button: 0, buttons: 0, clientX: 450, clientY: 350 });
    expect(useProjectStore.getState().selectedObjectIds).toEqual([obj.id]);
  });

  it.each([1, 2])('pans the full distance with button %i without an intermediate frame', async (button) => {
    const { overlay } = await setup('select', false);
    pointer(overlay, 'pointerdown', { button, buttons: button === 1 ? 4 : 2, clientX: 410, clientY: 310 });
    pointer(overlay, 'pointerup', { button, buttons: 0, clientX: 450, clientY: 340 });
    expect(useUiStore.getState().viewportOffset).toEqual({ x: -20, y: -15 });
    expect(document.querySelector('[role="menu"]')).toBeNull();
  });

  it('keeps the final slant on screen while saving', async () => {
    const shearObjects = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ shearObjects });
    const { obj, overlay } = await setup('select', true);
    pointer(overlay, 'pointerdown', { button: 0, buttons: 1, clientX: 430, clientY: 355 });
    pointer(overlay, 'pointerup', { button: 0, buttons: 0, clientX: 434, clientY: 355 });
    expect(shearObjects).toHaveBeenCalledOnce();
    expect(obj.transform.c).toBeCloseTo(0.2);
  });

  it.each(['no move', 'queued move', 'project refresh'])('resizes through release with %s', async (timing) => {
    const updateObjectBoundsBatch = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ updateObjectBoundsBatch });
    const { obj, overlay } = await setup('select', true);
    const project = structuredClone(useProjectStore.getState().project);
    pointer(overlay, 'pointerdown', { button: 0, buttons: 1, clientX: 440, clientY: 340 });
    if (timing === 'queued move') pointer(overlay, 'pointermove', { buttons: 1, clientX: 450, clientY: 350 });
    if (timing === 'project refresh') {
      pointer(overlay, 'pointermove', { buttons: 1, clientX: 460, clientY: 360 });
      flush();
      act(() => useProjectStore.setState({ project }));
    }
    pointer(overlay, 'pointerup', { button: 0, buttons: 0, clientX: 460, clientY: 360 });
    const bounds = { min: { x: 10, y: 10 }, max: { x: 30, y: 30 } };
    expect(updateObjectBoundsBatch).toHaveBeenCalledExactlyOnceWith([{ id: obj.id, bounds }]);
    expect(useProjectStore.getState().project?.objects[0].bounds).toEqual(bounds);
  });

  it.each([false, true])('keeps the release angle visible while saving a rotation (preview %s)', async (preview) => {
    const rotateObjects = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ rotateObjects });
    const { obj, overlay } = await setup('select', true);
    pointer(overlay, 'pointerdown', { button: 0, buttons: 1, clientX: 430, clientY: 296 });
    if (preview) {
      pointer(overlay, 'pointermove', { buttons: 1, clientX: 450, clientY: 310 });
      flush();
    }
    pointer(overlay, 'pointerup', { button: 0, buttons: 0, clientX: 464, clientY: 330 });
    expect(rotateObjects).toHaveBeenCalledExactlyOnceWith([obj.id], 90, { x: 15, y: 15 });
    expect(obj.transform.a).toBeCloseTo(0);
    expect(obj.transform.b).toBeCloseTo(1);
  });

  it.each(['rect', 'ellipse', 'polygon', 'star'] as const)('draws a quick %s out to the release point', async (tool) => {
    const addObject = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ addObject });
    const { overlay } = await setup(tool, false);
    pointer(overlay, 'pointerdown', { button: 0, buttons: 1, clientX: 460, clientY: 360 });
    pointer(overlay, 'pointerup', { button: 0, buttons: 0, clientX: 500, clientY: 390 });
    expect(addObject).toHaveBeenCalledExactlyOnceWith(expect.any(String), expect.any(String), expect.any(Object),
      { min: { x: 30, y: 30 }, max: { x: 50, y: 45 } });
  });

  it('accepts a captured release after a move with no buttons held', async () => {
    const addObject = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ addObject });
    const { overlay } = await setup('rect', false);
    overlay.hasPointerCapture = vi.fn().mockReturnValue(true);
    pointer(overlay, 'pointerdown', { button: 0, buttons: 1, clientX: 460, clientY: 360 });
    pointer(overlay, 'pointermove', { buttons: 1, clientX: 480, clientY: 375 });
    flush();
    pointer(overlay, 'pointermove', { buttons: 0, clientX: 500, clientY: 390 });
    pointer(overlay, 'pointerup', { button: 0, buttons: 0, clientX: 500, clientY: 390 });
    flush();
    expect(addObject).toHaveBeenCalledExactlyOnceWith(expect.any(String), expect.any(String), expect.any(Object),
      { min: { x: 30, y: 30 }, max: { x: 50, y: 45 } });
  });

  it('does not create a shape on a click or after cancellation', async () => {
    const addObject = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ addObject });
    const { overlay } = await setup('rect', false);
    pointer(overlay, 'pointerdown', { button: 0, buttons: 1, clientX: 460, clientY: 360 });
    pointer(overlay, 'pointerup', { button: 0, buttons: 0, clientX: 460, clientY: 360 });
    pointer(overlay, 'pointerdown', { button: 0, buttons: 1, clientX: 460, clientY: 360 });
    pointer(overlay, 'pointercancel', {});
    pointer(overlay, 'pointerup', { button: 0, buttons: 0, clientX: 500, clientY: 390 });
    expect(addObject).not.toHaveBeenCalled();
  });

  it.each(['pointercancel', 'lostpointercapture'])('ignores %s from another pointer during a move', async (end) => {
    const updateObjectBoundsBatch = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ updateObjectBoundsBatch });
    const { overlay } = await setup('select', false);
    pointer(overlay, 'pointerdown', { button: 0, buttons: 1, clientX: 430, clientY: 330 });
    pointer(overlay, end, { pointerId: 2 });
    pointer(overlay, 'pointerup', { button: 0, buttons: 0, clientX: 470, clientY: 330 });
    expect(updateObjectBoundsBatch).toHaveBeenCalledOnce();
  });

  it('never applies a drag to a different document with the same object IDs', async () => {
    const updateObjectBoundsBatch = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ updateObjectBoundsBatch });
    const { overlay } = await setup('select', true);
    const project = structuredClone(useProjectStore.getState().project!);
    project.objects[0].bounds = { min: { x: 60, y: 10 }, max: { x: 70, y: 20 } };
    pointer(overlay, 'pointerdown', { button: 0, buttons: 1, clientX: 430, clientY: 330 });
    pointer(overlay, 'pointermove', { buttons: 1, clientX: 470, clientY: 330 });
    flush();
    beginNewDocument();
    act(() => useProjectStore.setState({ project }));
    pointer(overlay, 'pointerup', { button: 0, buttons: 0, clientX: 470, clientY: 330 });
    expect(updateObjectBoundsBatch).not.toHaveBeenCalled();
    expect(project.objects[0].bounds.min.x).toBe(60);
  });

  it('cancels a captured drag when only another button is still down', async () => {
    const updateObjectBoundsBatch = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ updateObjectBoundsBatch });
    const { obj, overlay } = await setup('select', true);
    overlay.hasPointerCapture = vi.fn().mockReturnValue(true);
    pointer(overlay, 'pointerdown', { button: 0, buttons: 1, clientX: 430, clientY: 330 });
    pointer(overlay, 'pointermove', { buttons: 1, clientX: 470, clientY: 330 });
    flush();
    expect(obj.bounds.min.x).toBe(30);
    pointer(overlay, 'pointermove', { buttons: 2, clientX: 470, clientY: 330 });
    expect(obj.bounds.min.x).toBe(10);
    expect(updateObjectBoundsBatch).not.toHaveBeenCalled();
  });

  it('switching tools mid-drag puts the object back', async () => {
    const { obj, overlay } = await setup('select', false);
    const original = structuredClone(obj.bounds);
    pointer(overlay, 'pointerdown', { button: 0, buttons: 1, clientX: 430, clientY: 330 });
    pointer(overlay, 'pointermove', { buttons: 1, clientX: 450, clientY: 330 }); flush();
    pointer(overlay, 'pointermove', { buttons: 1, clientX: 470, clientY: 330 }); flush();
    expect(obj.bounds).not.toEqual(original);
    act(() => useUiStore.setState({ activeTool: 'rect' }));
    pointer(overlay, 'pointerup', { button: 0, buttons: 0, clientX: 470, clientY: 330 });
    expect(obj.bounds).toEqual(original);
  });

  it('pointercancel restores a two-point rotate preview', async () => {
    const { obj, overlay } = await setup('two_point_rotate_scale', true);
    const original = structuredClone({ bounds: obj.bounds, transform: obj.transform });
    pointer(overlay, 'pointerdown', { button: 0, buttons: 1, clientX: 400, clientY: 300 });
    pointer(overlay, 'pointerup', { button: 0, buttons: 0, clientX: 400, clientY: 300 });
    pointer(overlay, 'pointerdown', { button: 0, buttons: 1, clientX: 420, clientY: 300 });
    pointer(overlay, 'pointermove', { buttons: 1, clientX: 400, clientY: 320 }); flush();
    expect({ bounds: obj.bounds, transform: obj.transform }).not.toEqual(original);
    pointer(overlay, 'pointercancel', {});
    expect({ bounds: obj.bounds, transform: obj.transform }).toEqual(original);
  });
});

describe('Canvas right mouse button', () => {
  it('pans while the right button is dragged and opens no menu', () => {
    useProjectStore.setState({ project: makeProject() });
    const { container } = render(<Canvas />);
    const overlay = container.querySelectorAll('canvas')[1];
    flush();
    const start = useUiStore.getState().viewportOffset;
    pointer(overlay, 'pointerdown', { button: 2, buttons: 2, clientX: 100, clientY: 100 });
    // macOS sends the menu event at the press; it must wait for the release.
    fireEvent.contextMenu(overlay, { clientX: 100, clientY: 100 });
    expect(document.querySelector('[role="menu"]')).toBeNull();
    pointer(overlay, 'pointermove', { buttons: 2, clientX: 110, clientY: 100 });
    pointer(overlay, 'pointermove', { buttons: 2, clientX: 150, clientY: 130 });
    flush();
    // The view offset is in drawing units, so compare moves, not pixels.
    const first = useUiStore.getState().viewportOffset;
    expect(first).not.toEqual(start);
    pointer(overlay, 'pointermove', { buttons: 2, clientX: 200, clientY: 160 });
    flush();
    const second = useUiStore.getState().viewportOffset;
    expect(second.x - first.x).toBeCloseTo(first.x - start.x);
    expect(second.y - first.y).toBeCloseTo(first.y - start.y);
    pointer(overlay, 'pointerup', { button: 2, buttons: 0, clientX: 200, clientY: 160 });
    // Other systems send the menu event at the release; a pan swallows it.
    fireEvent.contextMenu(overlay, { clientX: 190, clientY: 160 });
    expect(document.querySelector('[role="menu"]')).toBeNull();
    pointer(overlay, 'pointermove', { buttons: 0, clientX: 300, clientY: 300 });
    flush();
    expect(useUiStore.getState().viewportOffset).toEqual(second);
  });

  it('opens the menu once when the right button is released without moving', () => {
    useProjectStore.setState({ project: makeProject() });
    const { container } = render(<Canvas />);
    const overlay = container.querySelectorAll('canvas')[1];
    flush();
    const start = useUiStore.getState().viewportOffset;
    pointer(overlay, 'pointerdown', { button: 2, buttons: 2, clientX: 100, clientY: 100 });
    fireEvent.contextMenu(overlay, { clientX: 100, clientY: 100 });
    expect(document.querySelector('[role="menu"]')).toBeNull();
    pointer(overlay, 'pointerup', { button: 2, buttons: 0, clientX: 101, clientY: 100 });
    fireEvent.contextMenu(overlay, { clientX: 101, clientY: 100 });
    expect(document.querySelectorAll('[role="menu"]')).toHaveLength(1);
    expect(useUiStore.getState().viewportOffset).toEqual(start);
  });

  it('still opens the menu from the keyboard menu key', () => {
    useProjectStore.setState({ project: makeProject() });
    const { container } = render(<Canvas />);
    const overlay = container.querySelectorAll('canvas')[1];
    fireEvent.contextMenu(overlay, { clientX: 100, clientY: 100 });
    expect(document.querySelectorAll('[role="menu"]')).toHaveLength(1);
  });
});

describe('Typing in a panel while Node Edit is active', () => {
  it.each(['input', 'textarea'])('keeps keys typed in an %s away from the nodes', (tag) => {
    const onKeyDown = vi.spyOn(NodeTool.prototype, 'onKeyDown').mockImplementation(() => {});
    useProjectStore.setState({ project: makeProject() });
    render(<Canvas />);
    const field = document.body.appendChild(document.createElement(tag));
    fireEvent.keyDown(field, { key: 'd' });
    fireEvent.keyDown(field, { key: 'Backspace' });
    field.remove();
    expect(onKeyDown).not.toHaveBeenCalled();
    fireEvent.keyDown(document.body, { key: 'd' });
    expect(onKeyDown).toHaveBeenCalledTimes(1);
  });

  it('keeps keys away from the nodes while a dialog is open, wherever focus rests', () => {
    const onKeyDown = vi.spyOn(NodeTool.prototype, 'onKeyDown').mockImplementation(() => {});
    useProjectStore.setState({ project: makeProject() });
    render(<Canvas />);
    const frame = document.body.appendChild(document.createElement('div'));
    frame.setAttribute('data-bb-dialog-frame', '');
    fireEvent.keyDown(frame, { key: 'a', ctrlKey: true });
    fireEvent.keyDown(document.body, { key: 'Backspace' });
    frame.remove();
    expect(onKeyDown).not.toHaveBeenCalled();
  });

  it('does not start panning when a space is typed in a field', () => {
    useProjectStore.setState({ project: makeProject() });
    useUiStore.setState({ activeTool: 'select' });
    const { container } = render(<Canvas />);
    const overlay = container.querySelectorAll('canvas')[1];
    flush();
    const start = useUiStore.getState().viewportOffset;
    const field = document.body.appendChild(document.createElement('input'));
    fireEvent.keyDown(field, { key: ' ', code: 'Space' });
    pointer(overlay, 'pointerdown', { button: 0, buttons: 1, clientX: 300, clientY: 300 });
    pointer(overlay, 'pointermove', { buttons: 1, clientX: 360, clientY: 340 });
    flush();
    field.remove();
    expect(useUiStore.getState().viewportOffset).toEqual(start);
  });
});

describe('Double-clicking text', () => {
  it.each([['design', 'words'], ['run', null]] as const)('in %s opens %s for editing', async (workspaceMode, expected) => {
    const text = makeProjectObject({
      id: 'words',
      // Curved text skips glyph measuring, which the mocked canvas cannot do.
      data: makeTextObjectData({ content: 'Hi', layout_mode: 'bend' }),
    });
    useProjectStore.setState({ project: makeProject({ objects: [text], layers: [makeLayer()] }) });
    useUiStore.setState({ activeTool: 'select', workspaceMode });
    const { container } = render(<Canvas />);
    act(() => useUiStore.setState({ viewportOffset: { x: 0, y: 0 }, zoom: 100 }));
    await act(async () => {
      fireEvent.doubleClick(container.querySelectorAll('canvas')[1], { clientX: 410, clientY: 310 });
    });
    expect(useUiStore.getState().textEditObjectId).toBe(expected);
  });
});

describe('Dragging a guide out of a ruler', () => {
  it.each([
    ['top', 'horizontal', { clientX: 420, clientY: 5 }],
    ['left', 'vertical', { clientX: 5, clientY: 320 }],
  ])('from the %s ruler makes a %s guide', (_ruler, axis, from) => {
    const addRulerGuide = vi.fn().mockResolvedValue(null);
    useProjectStore.setState({ project: makeProject(), addRulerGuide });
    useUiStore.setState({ activeTool: 'select' });
    const { container } = render(<Canvas />);
    act(() => useUiStore.setState({ viewportOffset: { x: 0, y: 0 }, zoom: 100 }));
    const overlay = container.querySelectorAll('canvas')[1];
    pointer(overlay, 'pointerdown', { button: 0, buttons: 1, ...from });
    pointer(overlay, 'pointermove', { buttons: 1, clientX: 420, clientY: 340 });
    flush();
    pointer(overlay, 'pointerup', { button: 0, buttons: 0, clientX: 420, clientY: 340 });
    expect(addRulerGuide).toHaveBeenCalledWith(axis, expect.any(Number));
  });
});
