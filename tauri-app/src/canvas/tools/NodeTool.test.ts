import { describe, it, expect, vi, beforeEach } from 'vitest';
import { beginNewDocument } from '../../stores/documentGeneration';
import { NodeTool } from './NodeTool';
import type { CanvasMouseEvent, ToolContext } from './types';
import { worldToScreen, type ViewportParams } from '../ViewportTransform';
import type { Project, ProjectObject, Transform2D, Bounds } from '../../types/project';
import { vectorService } from '../../services/vectorService';
import { useProjectStore } from '../../stores/projectStore';
import { makeProjectObject } from '../../test-utils/projectFixtures';
import { resolveCanvasPointerSnap } from '../pointerSnap';
import type { EditablePath, NodeId, NodeSelectionTarget } from '../../types/vector';
import { writeNodeClipboard } from '../../utils/nodeClipboard';

// Mock vectorService
vi.mock('../../services/vectorService', () => ({
  vectorService: {
    getEditablePath: vi.fn(),
    convertToPath: vi.fn(),
    updateNode: vi.fn(),
    updateNodesBatch: vi.fn(),
    setNodeType: vi.fn(),
    deleteNode: vi.fn(),
    deleteNodes: vi.fn(),
    insertNode: vi.fn(),
    deleteSegment: vi.fn(),
    breakPathAtNode: vi.fn(),
    convertSegmentToLine: vi.fn(),
    alignSegmentToAngle: vi.fn(),
    trimSegmentToIntersection: vi.fn(),
    extendEndpointToIntersection: vi.fn(),
    joinSubpaths: vi.fn(),
    togglePathClosed: vi.fn(),
    closeAndJoin: vi.fn(),
    convertSegmentToCurve: vi.fn(),
    copyNodes: vi.fn(),
    pasteNodes: vi.fn(),
    extractNodesToPath: vi.fn(),
  },
}));

vi.mock('../../utils/nodeClipboard', () => ({
  writeNodeClipboard: vi.fn(),
  readNodeClipboard: vi.fn(),
}));

vi.mock('../pointerSnap', () => ({
  resolveCanvasPointerSnap: vi.fn(),
}));

// Mock uiStore
const uiState = {
  nodeSubMode: 'select',
  nudgeStepMm: 5,
  nudgeStepFineMm: 1,
  nudgeStepCoarseMm: 20,
  setNodeEditNodeCount: vi.fn(),
  setNodeEditOpenPathObjectId: vi.fn(),
  setNodeSubMode: vi.fn(),
};

vi.mock('../../stores/uiStore', () => ({
  useUiStore: {
    getState: () => uiState,
  },
}));

const identity: Transform2D = { a: 1, b: 0, c: 0, d: 1, tx: 0, ty: 0 };
const originalRotateObjectsAndBakeActivePath = useProjectStore.getState().rotateObjectsAndBakeActivePath;
const originalCloseAndJoin = useProjectStore.getState().closeAndJoin;
const originalRemoveObject = useProjectStore.getState().removeObject;

const defaultVp: ViewportParams = {
  offset: { x: 200, y: 200 },
  zoom: 100,
  canvasWidth: 800,
  canvasHeight: 600,
};

const originVp: ViewportParams = {
  offset: { x: 0, y: 0 },
  zoom: 100,
  canvasWidth: 800,
  canvasHeight: 600,
};

function makeShapeObj(
  id: string,
  bounds: Bounds,
): ProjectObject {
  return makeProjectObject({
    id,
    name: id,
    transform: identity,
    bounds,
    layer_id: 'layer1',
    data: { type: 'shape', kind: 'rectangle', width: 10, height: 10, corner_radius: 0 },
  });
}

function makeVectorPathObj(
  id: string,
  bounds: Bounds,
): ProjectObject {
  return makeProjectObject({
    id,
    name: id,
    transform: identity,
    bounds,
    layer_id: 'layer1',
    data: { type: 'vector_path', path_data: 'M 0 0 L 10 0 L 10 10 Z', closed: true },
  });
}

function makeMouseEvent(overrides: Partial<CanvasMouseEvent> = {}): CanvasMouseEvent {
  return {
    screenX: 0,
    screenY: 0,
    worldX: 0,
    worldY: 0,
    snappedX: 0,
    snappedY: 0,
    button: 0,
    shiftKey: false,
    ctrlKey: false,
    altKey: false,
    ...overrides,
  };
}

function makeToolContext(overrides: Partial<ToolContext> = {}): ToolContext {
  return {
    vp: defaultVp,
    objects: [],
    selectedObjectIds: [],
    selectedLayerId: 'layer1',
    layers: [{ id: 'layer1', enabled: true }],
    snapEnabled: false,
    snapToObjects: false,
    gridSpacingMm: 10,
    selectObjects: vi.fn(),
    toggleObjectSelection: vi.fn(),
    addObject: vi.fn(),
    updateObject: vi.fn(),
    rotateObjects: vi.fn(),
    shearObjects: vi.fn(),
    updateObjectBoundsBatch: vi.fn(),
    scaleAndRotateObjects: vi.fn().mockResolvedValue(undefined),
    setCursorWorldPos: vi.fn(),
    setStatusMessage: vi.fn(),
    requestRender: vi.fn(),
    ...overrides,
  };
}

function deferred<T>(): {
  promise: Promise<T>;
  resolve: (value: T | PromiseLike<T>) => void;
} {
  let resolve!: (value: T | PromiseLike<T>) => void;
  const promise = new Promise<T>((res) => {
    resolve = res;
  });
  return { promise, resolve };
}

function primeStraightPathTool(tool: NodeTool, objectId = 'path1'): ProjectObject {
  const obj = makeVectorPathObj(objectId, { min: { x: 0, y: 0 }, max: { x: 10, y: 0 } });
  // @ts-expect-error private state setup
  tool.objectId = objectId;
  // @ts-expect-error private state setup
  tool.objectBounds = { min: { x: 0, y: 0 }, max: { x: 10, y: 0 } };
  // @ts-expect-error private state setup
  tool.pathBBox = { minX: 0, minY: 0, maxX: 10, maxY: 0, width: 10, height: 0 };
  // @ts-expect-error private state setup
  tool.editablePaths = [{
    closed: false,
    nodes: [
      {
        id: { subpath_idx: 0, command_idx: 0 },
        position: { x: 0, y: 0 },
        handle_in: null,
        handle_out: null,
        node_type: 'corner',
      },
      {
        id: { subpath_idx: 0, command_idx: 1 },
        position: { x: 10, y: 0 },
        handle_in: null,
        handle_out: null,
        node_type: 'corner',
      },
    ],
  }];
  return obj;
}

function primeThreeNodePathTool(tool: NodeTool, objectId = 'path1'): ProjectObject {
  const obj = makeVectorPathObj(objectId, { min: { x: 0, y: 0 }, max: { x: 20, y: 0 } });
  // @ts-expect-error private state setup
  tool.objectId = objectId;
  // @ts-expect-error private state setup
  tool.objectBounds = { min: { x: 0, y: 0 }, max: { x: 20, y: 0 } };
  // @ts-expect-error private state setup
  tool.pathBBox = { minX: 0, minY: 0, maxX: 20, maxY: 0, width: 20, height: 0 };
  // @ts-expect-error private state setup
  tool.editablePaths = [{
    closed: false,
    nodes: [
      {
        id: { subpath_idx: 0, command_idx: 0 },
        position: { x: 0, y: 0 },
        handle_in: null,
        handle_out: null,
        node_type: 'corner',
      },
      {
        id: { subpath_idx: 0, command_idx: 1 },
        position: { x: 10, y: 0 },
        handle_in: null,
        handle_out: null,
        node_type: 'corner',
      },
      {
        id: { subpath_idx: 0, command_idx: 2 },
        position: { x: 20, y: 0 },
        handle_in: null,
        handle_out: null,
        node_type: 'corner',
      },
    ],
  }];
  return obj;
}

function makeLineEditablePath(
  subpathIdx: number,
  start: { x: number; y: number },
  end: { x: number; y: number },
  closed = false,
): EditablePath {
  return {
    closed,
    nodes: [
      {
        id: { subpath_idx: subpathIdx, command_idx: 0 },
        position: start,
        handle_in: null,
        handle_out: null,
        node_type: 'corner',
      },
      {
        id: { subpath_idx: subpathIdx, command_idx: 1 },
        position: end,
        handle_in: null,
        handle_out: null,
        node_type: 'corner',
      },
    ],
  };
}

describe('NodeTool', () => {
  let tool: NodeTool;

  beforeEach(() => {
    tool = new NodeTool();
    vi.clearAllMocks();
    uiState.nodeSubMode = 'select';
    useProjectStore.setState({
      project: null,
      rotateObjectsAndBakeActivePath: originalRotateObjectsAndBakeActivePath,
      closeAndJoin: originalCloseAndJoin,
      removeObject: originalRemoveObject,
    });
    vi.mocked(vectorService.getEditablePath).mockResolvedValue([]);
    vi.mocked(vectorService.convertToPath).mockResolvedValue(
      makeVectorPathObj('converted', { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } }),
    );
    vi.mocked(vectorService.deleteNode).mockResolvedValue(
      makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } }),
    );
    vi.mocked(vectorService.deleteNodes).mockResolvedValue(
      makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } }),
    );
    vi.mocked(vectorService.insertNode).mockResolvedValue(
      makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } }),
    );
    vi.mocked(vectorService.deleteSegment).mockResolvedValue(
      makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } }),
    );
    vi.mocked(vectorService.breakPathAtNode).mockResolvedValue(
      makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } }),
    );
    vi.mocked(vectorService.setNodeType).mockResolvedValue(
      makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } }),
    );
    vi.mocked(vectorService.convertSegmentToLine).mockResolvedValue(
      makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } }),
    );
    vi.mocked(vectorService.convertSegmentToCurve).mockResolvedValue(
      makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } }),
    );
    vi.mocked(vectorService.trimSegmentToIntersection).mockResolvedValue(
      makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } }),
    );
    vi.mocked(vectorService.extendEndpointToIntersection).mockResolvedValue(
      makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } }),
    );
    vi.mocked(vectorService.copyNodes).mockResolvedValue({
      pathJson: '{"subpaths":[]}',
      pathData: 'M 0 0',
      bounds: { min: { x: 0, y: 0 }, max: { x: 0, y: 0 } },
      closed: false,
    });
    vi.mocked(resolveCanvasPointerSnap).mockImplementation(({ world }) => ({
      snapped: world,
      nextPreferredTargetKey: null,
    }));
  });

  it.each(['no move', 'partial move', 'loading'])('uses the release point for a fast node drag with %s', async (timing) => {
    const obj = makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 10, y: 0 } });
    const ctx = makeToolContext({ selectedObjectIds: [obj.id], objects: [obj], vp: originVp });
    const path = makeLineEditablePath(0, { x: 0, y: 0 }, { x: 10, y: 0 });
    const pending = deferred<EditablePath[]>();
    vi.mocked(vectorService.getEditablePath).mockResolvedValue([path]);
    vi.mocked(vectorService.updateNodesBatch).mockResolvedValue(obj);
    if (timing === 'loading') vi.mocked(vectorService.getEditablePath).mockReturnValueOnce(pending.promise);
    else await tool.prepareForSelection(ctx);

    tool.onMouseDown(makeMouseEvent({ screenX: 420, screenY: 300, worldX: 10, worldY: 0 }), ctx);
    if (timing === 'partial move') {
      tool.onMouseMove(makeMouseEvent({ screenX: 428, screenY: 304, worldX: 14, worldY: 2 }), ctx);
    }
    tool.onMouseUp(makeMouseEvent({ screenX: 440, screenY: 310, worldX: 20, worldY: 5 }), ctx);
    pending.resolve([path]);
    await vi.waitFor(() => expect(vectorService.updateNodesBatch).toHaveBeenCalledExactlyOnceWith('path1', [
      { node_id: { subpath_idx: 0, command_idx: 1 }, x: 20, y: 5, handle_type: null },
    ]));
    expect(tool.getCursor()).not.toBe('grabbing');
  });

  it('waits for the previous node edit to reload before finishing the next drag', async () => {
    const obj = primeStraightPathTool(tool);
    const ctx = makeToolContext({ selectedObjectIds: [obj.id], objects: [obj], vp: originVp });
    const pending = deferred<ProjectObject>();
    const edited = { ...obj, bounds: { min: { x: 0, y: 0 }, max: { x: 20, y: 0 } } };
    useProjectStore.setState({ project: { objects: [obj] } as unknown as Project });
    vi.mocked(vectorService.getEditablePath).mockResolvedValue([
      makeLineEditablePath(0, { x: 0, y: 0 }, { x: 20, y: 0 }),
    ]);
    vi.mocked(vectorService.updateNodesBatch).mockReturnValueOnce(pending.promise).mockResolvedValue(edited);
    const at = (x: number) => makeMouseEvent({ screenX: 400 + 2 * x, screenY: 300, worldX: x, worldY: 0 });
    tool.onMouseDown(at(10), ctx);
    tool.onMouseUp(at(20), ctx);
    tool.onMouseDown(at(20), ctx);
    tool.onMouseUp(at(30), ctx);
    expect(vectorService.updateNodesBatch).toHaveBeenCalledOnce();
    pending.resolve(edited);

    await vi.waitFor(() => expect(vectorService.updateNodesBatch).toHaveBeenCalledTimes(2));
    expect(vectorService.updateNodesBatch).toHaveBeenLastCalledWith('path1', [
      { node_id: { subpath_idx: 0, command_idx: 1 }, x: 30, y: 0, handle_type: null },
    ]);
  });

  it('Escape cancels a drag whose path has not loaded yet', async () => {
    const pending = deferred<EditablePath[]>();
    vi.mocked(vectorService.getEditablePath).mockReturnValue(pending.promise);
    const obj = makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 10, y: 0 } });
    const ctx = makeToolContext({ selectedObjectIds: [obj.id], objects: [obj], vp: originVp });
    tool.onMouseDown(makeMouseEvent({ screenX: 420, screenY: 300, worldX: 10 }), ctx);
    tool.onKeyDown(new KeyboardEvent('keydown', { key: 'Escape' }), ctx);
    tool.onMouseUp(makeMouseEvent({ screenX: 440, screenY: 300, worldX: 20 }), ctx);
    pending.resolve([makeLineEditablePath(0, { x: 0, y: 0 }, { x: 10, y: 0 })]);
    await vi.waitFor(() => expect(tool.getNodeCount()).toBe(2));
    expect(vectorService.updateNodesBatch).not.toHaveBeenCalled();
  });

  it.each(['release', 'reset'])('does not revive a drag when node loading finishes after %s', async (end) => {
    const pending = deferred<EditablePath[]>();
    vi.mocked(vectorService.getEditablePath).mockReturnValue(pending.promise);
    const obj = makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 10, y: 0 } });
    const ctx = makeToolContext({ selectedObjectIds: ['path1'], objects: [obj], vp: originVp });
    const down = makeMouseEvent({ screenX: 400, screenY: 300, worldX: 0, worldY: 0 });
    tool.onMouseDown(down, ctx);
    if (end === 'release') tool.onMouseUp(down, ctx); else tool.reset();
    pending.resolve([{ closed: false, nodes: [0, 10].map((x, command_idx) => ({
      id: { subpath_idx: 0, command_idx }, position: { x, y: 0 },
      handle_in: null, handle_out: null, node_type: 'corner',
    })) }]);
    await pending.promise;
    await Promise.resolve();
    await Promise.resolve();
    tool.onMouseMove(makeMouseEvent({ screenX: 440, screenY: 320, worldX: 20, worldY: 10 }), ctx);
    tool.onMouseUp(down, ctx);
    expect(vectorService.updateNodesBatch).not.toHaveBeenCalled();
    expect(tool.getCursor()).not.toBe('grabbing');
  });

  it('still selects the clicked node when loading finishes after a quick click', async () => {
    const pending = deferred<EditablePath[]>();
    vi.mocked(vectorService.getEditablePath).mockReturnValue(pending.promise);
    const obj = makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 10, y: 0 } });
    const ctx = makeToolContext({ selectedObjectIds: ['path1'], objects: [obj], vp: originVp });
    const down = makeMouseEvent({ screenX: 400, screenY: 300, worldX: 0, worldY: 0 });
    tool.onMouseDown(down, ctx);
    tool.onMouseUp(down, ctx);
    pending.resolve([{ closed: false, nodes: [0, 10].map((x, command_idx) => ({
      id: { subpath_idx: 0, command_idx }, position: { x, y: 0 },
      handle_in: null, handle_out: null, node_type: 'corner',
    })) }]);
    await pending.promise;
    // Replies pass through the document-reply guard: one more turn.
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();
    const overlay = tool.getOverlay();
    if (overlay.type !== 'node-edit') throw new Error('Expected node-edit overlay');
    expect(overlay.primaryTarget).toMatchObject({ kind: 'node', nodeId: { subpath_idx: 0, command_idx: 0 } });
    expect(tool.getCursor()).not.toBe('grabbing');
  });

  it('has name "node"', () => {
    expect(tool.name).toBe('node');
  });

  it('returns "none" overlay when no paths are loaded', () => {
    expect(tool.getOverlay()).toEqual({ type: 'none' });
  });

  it('returns "default" cursor in idle state', () => {
    expect(tool.getCursor()).toBe('default');
  });

  it('shows status message when no object is selected', () => {
    const ctx = makeToolContext({ selectedObjectIds: [] });
    tool.onMouseDown(makeMouseEvent(), ctx);
    expect(ctx.setStatusMessage).toHaveBeenCalledWith(
      'Select a vector path to edit nodes',
    );
  });

  it('allows multiple selected objects while loading the active vector path', async () => {
    const objA = makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } });
    const objB = makeVectorPathObj('path2', { min: { x: 20, y: 0 }, max: { x: 30, y: 10 } });
    const ctx = makeToolContext({
      selectedObjectIds: ['path1', 'path2'],
      objects: [objA, objB],
    });

    await tool.prepareForSelection(ctx);

    expect(ctx.setStatusMessage).not.toHaveBeenCalled();
    expect(vectorService.getEditablePath).toHaveBeenCalledWith('path1');
  });

  it('triggers auto-conversion when selected object is not a vector path', () => {
    const obj = makeShapeObj('shape1', { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } });
    const ctx = makeToolContext({
      selectedObjectIds: ['shape1'],
      objects: [obj],
    });
    tool.onMouseDown(makeMouseEvent(), ctx);
    // onMouseDown calls prepareForSelection asynchronously, which will attempt conversion
    // No synchronous status message — the conversion happens in the async path
    expect(ctx.setStatusMessage).not.toHaveBeenCalled();
  });

  it('preloads editable path for a selected vector path', async () => {
    vi.mocked(vectorService.getEditablePath).mockResolvedValueOnce([
      { closed: true, nodes: [] },
    ]);
    const obj = makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } });
    const ctx = makeToolContext({
      selectedObjectIds: ['path1'],
      objects: [obj],
    });

    await tool.prepareForSelection(ctx);

    expect(vectorService.getEditablePath).toHaveBeenCalledWith('path1');
    expect(tool.getOverlay()).toMatchObject({ type: 'node-edit', objectId: 'path1' });
    expect(uiState.setNodeEditOpenPathObjectId).toHaveBeenCalledWith(null);
  });

  it('stops editing when the object is locked while its nodes are showing', async () => {
    const object = makeVectorPathObj('vp1', { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } });
    vi.mocked(vectorService.getEditablePath).mockResolvedValue([{
      subpath_idx: 0,
      is_closed: false,
      nodes: [
        { id: { subpath_idx: 0, command_idx: 0 }, position: { x: 0, y: 0 }, node_type: 'corner', handle_in: null, handle_out: null },
        { id: { subpath_idx: 0, command_idx: 1 }, position: { x: 10, y: 0 }, node_type: 'corner', handle_in: null, handle_out: null },
      ],
    } as unknown as EditablePath]);
    const tool = new NodeTool();
    const open = makeToolContext({ objects: [object], selectedObjectIds: ['vp1'] });
    await tool.prepareForSelection(open);
    expect(tool.getOverlay().type).toBe('node-edit');

    const locked = makeToolContext({ objects: [{ ...object, locked: true }], selectedObjectIds: ['vp1'] });
    tool.onMouseDown(makeMouseEvent({ screenX: 200, screenY: 200 }), locked);
    await Promise.resolve();

    expect(tool.getOverlay().type).toBe('none');
    expect(locked.setStatusMessage).toHaveBeenCalled();
  });

  it('reports open subpaths from the loaded node geometry', async () => {
    vi.mocked(vectorService.getEditablePath).mockResolvedValueOnce([
      { closed: true, nodes: [] },
      makeLineEditablePath(1, { x: 0, y: 0 }, { x: 10, y: 0 }),
    ]);
    const obj = makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } });
    const ctx = makeToolContext({
      selectedObjectIds: ['path1'],
      objects: [obj],
    });

    await tool.prepareForSelection(ctx);

    expect(uiState.setNodeEditOpenPathObjectId).toHaveBeenCalledWith('path1');
  });

  it('maps editable nodes from the freshly loaded path when frontend path data is stale after a move', async () => {
    const freshPaths = [{
      closed: true,
      nodes: [
        {
          id: { subpath_idx: 0, command_idx: 0 },
          position: { x: 100, y: 100 },
          handle_in: null,
          handle_out: null,
          node_type: 'corner' as const,
        },
        {
          id: { subpath_idx: 0, command_idx: 1 },
          position: { x: 110, y: 100 },
          handle_in: null,
          handle_out: null,
          node_type: 'corner' as const,
        },
        {
          id: { subpath_idx: 0, command_idx: 2 },
          position: { x: 110, y: 110 },
          handle_in: null,
          handle_out: null,
          node_type: 'corner' as const,
        },
      ],
    }];
    vi.mocked(vectorService.getEditablePath).mockResolvedValueOnce(freshPaths);
    const staleFrontendObj = makeVectorPathObj('path1', {
      min: { x: 100, y: 100 },
      max: { x: 110, y: 110 },
    });
    const ctx = makeToolContext({
      selectedObjectIds: ['path1'],
      objects: [staleFrontendObj],
    });

    await tool.prepareForSelection(ctx);

    const overlay = tool.getOverlay();
    if (overlay.type !== 'node-edit' || !overlay.nodeToWorld) {
      throw new Error('Expected node-edit overlay');
    }
    expect(overlay.nodeToWorld(freshPaths[0].nodes[0].position)).toEqual({ x: 100, y: 100 });
    expect(overlay.nodeToWorld(freshPaths[0].nodes[2].position)).toEqual({ x: 110, y: 110 });
  });

  it.each([
    ['shape', { type: 'shape', kind: 'rectangle', width: 10, height: 10, corner_radius: 0 }],
    ['polygon', { type: 'polygon', sides: 6, radius: 5 }],
    ['star', { type: 'star', points: 5, bulge: 0, ratio: 0.5, dual_radius: false, ratio2: null, corner_radius: 0, corner_radii: [] }],
  ] as [string, ProjectObject['data']][])('shows the nodes of a %s without converting it', async (_name, data) => {
    // The backend gives an unconverted object's nodes in canvas coordinates.
    vi.mocked(vectorService.getEditablePath).mockResolvedValueOnce([
      makeLineEditablePath(0, { x: 20, y: 30 }, { x: 60, y: 30 }, true),
    ]);
    const object = {
      ...makeShapeObj('obj1', { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } }),
      transform: { a: 0, b: 1, c: -1, d: 0, tx: 5, ty: 6 },
      data,
    };

    await tool.prepareForSelection(makeToolContext({ selectedObjectIds: ['obj1'], objects: [object] }));

    expect(vectorService.convertToPath).not.toHaveBeenCalled();
    const overlay = tool.getOverlay();
    if (overlay.type !== 'node-edit' || !overlay.nodeToWorld) throw new Error('Expected node-edit overlay');
    expect(overlay.nodeToWorld({ x: 60, y: 30 })).toEqual({ x: 60, y: 30 });
  });

  it('dragging a node of an unconverted shape sends one edit and takes over the converted object', async () => {
    const shape = makeShapeObj('shape1', { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } });
    useProjectStore.setState({ project: { objects: [shape] } as unknown as Project });
    vi.mocked(vectorService.getEditablePath).mockResolvedValue([
      makeLineEditablePath(0, { x: 0, y: 0 }, { x: 10, y: 0 }, true),
    ]);
    const converted = makeVectorPathObj('shape1', { min: { x: 0, y: 0 }, max: { x: 14, y: 10 } });
    vi.mocked(vectorService.updateNodesBatch).mockResolvedValue(converted);
    const ctx = makeToolContext({ selectedObjectIds: ['shape1'], objects: [shape] });
    await tool.prepareForSelection(ctx);

    const at = (x: number, y: number) => {
      const screen = worldToScreen({ x, y }, ctx.vp);
      return makeMouseEvent({ screenX: screen.x, screenY: screen.y, worldX: x, worldY: y, snappedX: x, snappedY: y });
    };
    tool.onMouseDown(at(10, 0), ctx);
    tool.onMouseMove(at(14, 3), ctx);
    tool.onMouseUp(at(14, 3), ctx);
    await vi.waitFor(() => {
      expect(useProjectStore.getState().project?.objects[0].data.type).toBe('vector_path');
    });

    expect(vectorService.convertToPath).not.toHaveBeenCalled();
    expect(vectorService.updateNodesBatch).toHaveBeenCalledTimes(1);
    expect(vectorService.updateNodesBatch).toHaveBeenCalledWith('shape1', [
      { node_id: { subpath_idx: 0, command_idx: 1 }, x: 14, y: 3, handle_type: null },
    ]);
  });

  it('shows and moves the nodes of a rotated path where they are drawn, without baking the rotation', async () => {
    // A quarter turn about the middle (5, 5).
    const rotated = {
      ...makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } }),
      transform: { a: 0, b: 1, c: -1, d: 0, tx: 0, ty: 0 },
    };
    const square: EditablePath = {
      closed: true,
      nodes: ([[0, 0], [10, 0], [10, 10]] as const).map(([x, y], command_idx) => ({
        id: { subpath_idx: 0, command_idx },
        incoming_segment: command_idx === 0 ? 'move' : 'line',
        position: { x, y },
        handle_in: null,
        handle_out: null,
        node_type: 'corner',
      })),
    };
    vi.mocked(vectorService.getEditablePath).mockResolvedValue([square]);
    vi.mocked(vectorService.updateNodesBatch).mockResolvedValue(rotated);
    const ctx = makeToolContext({ selectedObjectIds: ['path1'], objects: [rotated] });
    await tool.prepareForSelection(ctx);

    expect(vectorService.convertToPath).not.toHaveBeenCalled();
    const overlay = tool.getOverlay();
    if (overlay.type !== 'node-edit' || !overlay.nodeToWorld) throw new Error('Expected node-edit overlay');
    expect(overlay.nodeToWorld({ x: 10, y: 0 })).toEqual({ x: 10, y: 10 });

    // Drag the node drawn at (10, 10) two to the right: up by two in the path's own coordinates.
    const at = (x: number, y: number) => {
      const screen = worldToScreen({ x, y }, ctx.vp);
      return makeMouseEvent({ screenX: screen.x, screenY: screen.y, worldX: x, worldY: y, snappedX: x, snappedY: y });
    };
    tool.onMouseDown(at(10, 10), ctx);
    tool.onMouseMove(at(12, 10), ctx);
    tool.onMouseUp(at(12, 10), ctx);
    const [, updates] = vi.mocked(vectorService.updateNodesBatch).mock.calls[0];
    expect(updates).toHaveLength(1);
    expect(updates[0].node_id.command_idx).toBe(1);
    expect(updates[0].x).toBeCloseTo(10, 9);
    expect(updates[0].y).toBeCloseTo(-2, 9);
  });

  it.each([
    ['the edit reloads the nodes', false],
    ['the canvas reloads them as well', true],
  ])('holding an arrow key on a rotated path adds up the later steps when %s', async (_name, canvasReloads) => {
    // The first edit stores the path unturned, so nudges measured against the
    // turned one must not be sent after it.
    const rotated = {
      ...makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } }),
      transform: { a: 0, b: 1, c: -1, d: 0, tx: 0, ty: 0 },
    };
    const stored = makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 15, y: 10 } });
    useProjectStore.setState({ project: { objects: [rotated] } as unknown as Project });
    const nodes = (points: [number, number][]): EditablePath[] => [{
      closed: true,
      nodes: points.map(([x, y], command_idx) => ({
        id: { subpath_idx: 0, command_idx },
        incoming_segment: command_idx === 0 ? 'move' : 'line',
        position: { x, y },
        handle_in: null,
        handle_out: null,
        node_type: 'corner',
      })),
    }];
    vi.mocked(vectorService.getEditablePath)
      .mockResolvedValueOnce(nodes([[0, 0], [10, 0], [10, 10]]))
      .mockResolvedValueOnce(nodes([[10, 0], [15, 10], [0, 10]]))
      .mockImplementation(() => new Promise((resolve) => {
        setTimeout(() => resolve(nodes([[10, 0], [15, 10], [0, 10]])), 20);
      }));
    const first = deferred<ProjectObject>();
    vi.mocked(vectorService.updateNodesBatch).mockReturnValueOnce(first.promise).mockResolvedValue(stored);
    const ctx = makeToolContext({ selectedObjectIds: ['path1'], objects: [rotated] });
    await tool.prepareForSelection(ctx);
    // @ts-expect-error private state setup
    tool.selectOnly({ kind: 'node', nodeId: { subpath_idx: 0, command_idx: 1 } });

    for (let i = 0; i < 3; i++) tool.onKeyDown(new KeyboardEvent('keydown', { key: 'ArrowRight' }), ctx);
    expect(vectorService.updateNodesBatch).toHaveBeenCalledTimes(1);
    // The canvas prepares the tool again whenever the project changes.
    const unsubscribe = canvasReloads
      ? useProjectStore.subscribe(() => queueMicrotask(() => void tool.prepareForSelection(ctx)))
      : () => {};
    first.resolve(stored);

    await vi.waitFor(() => expect(vectorService.updateNodesBatch).toHaveBeenCalledTimes(2));
    unsubscribe();
    expect(vi.mocked(vectorService.updateNodesBatch).mock.calls[1][1]).toEqual([
      { node_id: { subpath_idx: 0, command_idx: 1 }, x: 25, y: 10, handle_type: null },
    ]);
  });

  it.each([false, true])('bends a perfectly level line (preview %s)', (preview) => {
    const obj = primeStraightPathTool(tool);
    const ctx = makeToolContext({ vp: originVp, selectedObjectIds: ['path1'], objects: [obj] });
    vi.mocked(vectorService.updateNodesBatch).mockResolvedValue(obj);
    const near = { ...ctx, vp: { ...originVp, zoom: 1000 } };
    const nearAt = (x: number, y: number) => {
      const screen = worldToScreen({ x, y }, near.vp);
      return makeMouseEvent({ screenX: screen.x, screenY: screen.y, worldX: x, worldY: y, snappedX: x, snappedY: y });
    };
    tool.onMouseDown(nearAt(5, 0), near);
    if (preview) {
      tool.onMouseMove(nearAt(5, 1), near);
      tool.onMouseMove(nearAt(5, 4), near);
    }
    tool.onMouseUp(nearAt(5, 4), near);

    const [, updates] = vi.mocked(vectorService.updateNodesBatch).mock.calls[0];
    expect(updates.map((update) => update.handle_type).sort()).toEqual(['in', 'out']);
    expect(updates.some((update) => Math.abs(update.y) > 1)).toBe(true);
  });

  it('bends the closing side of a closed shape', async () => {
    const shape = makeShapeObj('shape1', { min: { x: 0, y: 0 }, max: { x: 100, y: 100 } });
    vi.mocked(vectorService.getEditablePath).mockResolvedValue([{
      closed: true,
      nodes: ([[0, 0], [100, 0], [100, 100], [0, 100]] as const).map(([x, y], command_idx) => ({
        id: { subpath_idx: 0, command_idx },
        incoming_segment: command_idx === 0 ? 'move' : 'line',
        position: { x, y },
        handle_in: null,
        handle_out: null,
        node_type: 'corner',
      })),
    }]);
    vi.mocked(vectorService.updateNodesBatch).mockResolvedValue(shape);
    const ctx = makeToolContext({ selectedObjectIds: ['shape1'], objects: [shape] });
    await tool.prepareForSelection(ctx);
    const at = (x: number, y: number) => {
      const screen = worldToScreen({ x, y }, ctx.vp);
      return makeMouseEvent({ screenX: screen.x, screenY: screen.y, worldX: x, worldY: y, snappedX: x, snappedY: y });
    };

    // The left side has no command of its own: Close draws it.
    tool.onMouseDown(at(0, 50), ctx);
    tool.onMouseMove(at(-10, 50), ctx);
    tool.onMouseMove(at(-20, 50), ctx);
    tool.onMouseUp(at(-20, 50), ctx);

    const [, updates] = vi.mocked(vectorService.updateNodesBatch).mock.calls[0];
    expect(updates.map(({ node_id, handle_type }) => [node_id.command_idx, handle_type]).sort())
      .toEqual([[0, 'in'], [3, 'out']]);
  });

  it.each([
    ['the middle', 50, 0.5],
    ['off center', 30, 0.3],
  ])('pulls a side grabbed at %s into one bow under the pointer', async (_name, grabX, t) => {
    const obj = makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 100, y: 0 } });
    vi.mocked(vectorService.getEditablePath)
      .mockResolvedValue([makeLineEditablePath(0, { x: 0, y: 0 }, { x: 100, y: 0 })]);
    vi.mocked(vectorService.updateNodesBatch).mockResolvedValue(obj);
    const ctx = makeToolContext({ selectedObjectIds: ['path1'], objects: [obj] });
    await tool.prepareForSelection(ctx);
    const at = (x: number, y: number) => {
      const screen = worldToScreen({ x, y }, ctx.vp);
      return makeMouseEvent({ screenX: screen.x, screenY: screen.y, worldX: x, worldY: y, snappedX: x, snappedY: y });
    };

    tool.onMouseDown(at(grabX, 0), ctx);
    tool.onMouseMove(at(grabX, 10), ctx);
    tool.onMouseMove(at(grabX, 20), ctx);
    tool.onMouseUp(at(grabX, 20), ctx);

    const [, updates] = vi.mocked(vectorService.updateNodesBatch).mock.calls[0];
    const out = updates.find(({ handle_type }) => handle_type === 'out')!;
    const into = updates.find(({ handle_type }) => handle_type === 'in')!;
    // Both handles leave the line on the same side, by the same amount.
    expect(out.y).toBeGreaterThan(0);
    expect(into.y).toBeCloseTo(out.y);
    const a = 3 * (1 - t) ** 2 * t;
    const b = 3 * (1 - t) * t ** 2;
    expect(a * out.x + b * into.x + t ** 3 * 100).toBeCloseTo(grabX);
    expect(a * out.y + b * into.y).toBeCloseTo(20);
  });

  it('a nudge right after another edit of a rotated path waits for the new nodes', async () => {
    const rotated = {
      ...makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } }),
      transform: { a: 0, b: 1, c: -1, d: 0, tx: 0, ty: 0 },
    };
    const stored = makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } });
    useProjectStore.setState({ project: { objects: [rotated] } as unknown as Project });
    vi.mocked(vectorService.getEditablePath)
      .mockResolvedValueOnce([makeLineEditablePath(0, { x: 0, y: 0 }, { x: 10, y: 10 })])
      .mockResolvedValue([makeLineEditablePath(0, { x: 10, y: 0 }, { x: 0, y: 10 })]);
    const pending = deferred<ProjectObject>();
    vi.mocked(vectorService.setNodeType).mockReturnValueOnce(pending.promise);
    vi.mocked(vectorService.updateNodesBatch).mockResolvedValue(stored);
    const ctx = makeToolContext({ selectedObjectIds: ['path1'], objects: [rotated] });
    await tool.prepareForSelection(ctx);
    // @ts-expect-error private state setup
    tool.selectOnly({ kind: 'node', nodeId: { subpath_idx: 0, command_idx: 1 } });

    tool.onKeyDown(new KeyboardEvent('keydown', { key: 's' }), ctx);
    expect(vectorService.setNodeType).toHaveBeenCalledTimes(1);
    tool.onKeyDown(new KeyboardEvent('keydown', { key: 'ArrowRight' }), ctx);
    expect(vectorService.updateNodesBatch).not.toHaveBeenCalled();
    pending.resolve(stored);

    await vi.waitFor(() => expect(vectorService.updateNodesBatch).toHaveBeenCalledTimes(1));
    expect(vi.mocked(vectorService.updateNodesBatch).mock.calls[0][1]).toEqual([
      { node_id: { subpath_idx: 0, command_idx: 1 }, x: 5, y: 10, handle_type: null },
    ]);
  });

  it.each([
    ['a refused edit does not release a waiting nudge early', ['ArrowRight', 'ArrowRight', 'c'], 2],
    ['waiting nudges that cancel out send nothing', ['ArrowRight', 'ArrowRight', 'ArrowLeft'], 1],
  ])('%s', async (_name, keys, sent) => {
    const rotated = {
      ...makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } }),
      transform: { a: 0, b: 1, c: -1, d: 0, tx: 0, ty: 0 },
    };
    const stored = makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } });
    useProjectStore.setState({ project: { objects: [rotated] } as unknown as Project });
    const reload = deferred<EditablePath[]>();
    vi.mocked(vectorService.getEditablePath)
      .mockResolvedValueOnce([makeLineEditablePath(0, { x: 0, y: 0 }, { x: 10, y: 10 })])
      .mockReturnValueOnce(reload.promise)
      .mockResolvedValue([makeLineEditablePath(0, { x: 10, y: 0 }, { x: 0, y: 10 })]);
    vi.mocked(vectorService.updateNodesBatch).mockResolvedValue(stored);
    vi.mocked(vectorService.setNodeType).mockRejectedValueOnce(new Error('Node type is already set'));
    const ctx = makeToolContext({ selectedObjectIds: ['path1'], objects: [rotated] });
    await tool.prepareForSelection(ctx);
    // @ts-expect-error private state setup
    tool.selectOnly({ kind: 'node', nodeId: { subpath_idx: 0, command_idx: 1 } });

    for (const key of keys) tool.onKeyDown(new KeyboardEvent('keydown', { key }), ctx);
    // The refusal arrives while the first nudge is still reloading its nodes.
    await new Promise((resolve) => setTimeout(resolve, 5));
    expect(vectorService.updateNodesBatch).toHaveBeenCalledTimes(1);
    reload.resolve([makeLineEditablePath(0, { x: 10, y: 0 }, { x: 0, y: 10 })]);
    await new Promise((resolve) => setTimeout(resolve, 5));

    expect(vectorService.updateNodesBatch).toHaveBeenCalledTimes(sent);
    if (sent === 2) {
      expect(vi.mocked(vectorService.updateNodesBatch).mock.calls[1][1]).toEqual([
        { node_id: { subpath_idx: 0, command_idx: 1 }, x: 5, y: 10, handle_type: null },
      ]);
    }
  });

  it('puts the real path back on screen when an edit is refused', async () => {
    const obj = primeStraightPathTool(tool);
    const stored = makeLineEditablePath(0, { x: 0, y: 0 }, { x: 10, y: 0 });
    vi.mocked(vectorService.getEditablePath).mockResolvedValue([stored]);
    vi.mocked(vectorService.updateNodesBatch).mockRejectedValueOnce(new Error('refused'));
    const ctx = makeToolContext({ vp: originVp, selectedObjectIds: ['path1'], objects: [obj] });
    const at = (x: number, y: number) => {
      const screen = worldToScreen({ x, y }, ctx.vp);
      return makeMouseEvent({ screenX: screen.x, screenY: screen.y, worldX: x, worldY: y, snappedX: x, snappedY: y });
    };
    tool.onMouseDown(at(10, 0), ctx);
    tool.onMouseMove(at(30, 0), ctx);
    tool.onMouseUp(at(30, 0), ctx);

    await vi.waitFor(() => {
      const overlay = tool.getOverlay();
      expect(overlay.type === 'node-edit' && overlay.paths[0].nodes[1].position).toEqual({ x: 10, y: 0 });
    });
  });

  it('a click on another selected shape switches to its nodes without converting it', async () => {
    const path = primeStraightPathTool(tool);
    const shape = makeShapeObj('shape2', { min: { x: 100, y: 100 }, max: { x: 140, y: 140 } });
    vi.mocked(vectorService.getEditablePath).mockResolvedValue([
      makeLineEditablePath(0, { x: 100, y: 100 }, { x: 140, y: 100 }, true),
    ]);
    const ctx = makeToolContext({ selectedObjectIds: ['path1', 'shape2'], objects: [path, shape] });
    const screen = worldToScreen({ x: 120, y: 100 }, ctx.vp);
    tool.onMouseDown(makeMouseEvent({ screenX: screen.x, screenY: screen.y, worldX: 120, worldY: 100 }), ctx);

    await vi.waitFor(() => expect(vectorService.getEditablePath).toHaveBeenCalledWith('shape2'));
    expect(vectorService.convertToPath).not.toHaveBeenCalled();
  });

  it('reloads editable paths when the selected object data changes', async () => {
    const obj = makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } });
    vi.mocked(vectorService.getEditablePath)
      .mockResolvedValueOnce([{ closed: true, nodes: [] }])
      .mockResolvedValueOnce([{ closed: true, nodes: [] }]);

    const firstCtx = makeToolContext({
      selectedObjectIds: ['path1'],
      objects: [obj],
    });
    await tool.prepareForSelection(firstCtx);

    const changed = {
      ...obj,
      data: { ...obj.data, path_data: 'M 0 0 L 20 0 L 20 10 Z' as const },
    };
    const secondCtx = makeToolContext({
      selectedObjectIds: ['path1'],
      objects: [changed],
    });
    await tool.prepareForSelection(secondCtx);

    expect(vectorService.getEditablePath).toHaveBeenCalledTimes(2);
  });

  it('ignores stale editable-path loads that resolve after a newer load', async () => {
    const obj = makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } });
    const firstLoad = deferred<EditablePath[]>();
    const secondLoad = deferred<EditablePath[]>();
    vi.mocked(vectorService.getEditablePath)
      .mockReturnValueOnce(firstLoad.promise)
      .mockReturnValueOnce(secondLoad.promise);
    const ctx = makeToolContext({
      selectedObjectIds: ['path1'],
      objects: [obj],
    });

    // @ts-expect-error private method test
    const firstPromise = tool.loadEditablePath('path1', ctx);
    // @ts-expect-error private method test
    const secondPromise = tool.loadEditablePath('path1', ctx);

    secondLoad.resolve([makeLineEditablePath(0, { x: 0, y: 0 }, { x: 10, y: 0 }, true)]);
    await secondPromise;
    firstLoad.resolve([makeLineEditablePath(0, { x: 0, y: 0 }, { x: 10, y: 0 }, false)]);
    await firstPromise;

    const overlay = tool.getOverlay();
    if (overlay.type !== 'node-edit') throw new Error('Expected node-edit overlay');
    expect(overlay.paths[0].closed).toBe(true);
  });

  it('preserves node selection when project refresh reloads the same editable path', async () => {
    const obj = makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 10, y: 0 } });
    const selectedTarget: NodeSelectionTarget = {
      kind: 'handle',
      nodeId: { subpath_idx: 0, command_idx: 1 },
      handleType: 'in',
    };
    const freshPath = [{
      closed: false,
      nodes: [
        {
          id: { subpath_idx: 0, command_idx: 0 },
          position: { x: 0, y: 0 },
          handle_in: null,
          handle_out: { x: 3, y: 0 },
          node_type: 'corner' as const,
        },
        {
          id: { subpath_idx: 0, command_idx: 1 },
          position: { x: 10, y: 0 },
          handle_in: { x: 7, y: 0 },
          handle_out: null,
          node_type: 'corner' as const,
        },
      ],
    }];
    vi.mocked(vectorService.getEditablePath).mockResolvedValueOnce(freshPath);
    // @ts-expect-error private state setup
    tool.objectId = 'path1';
    // @ts-expect-error private state setup
    tool.editablePaths = freshPath;
    // @ts-expect-error private state setup
    tool.selectedTargets = [selectedTarget];
    // @ts-expect-error private state setup
    tool.primaryTarget = selectedTarget;
    // @ts-expect-error private state setup
    tool.loadedSignature = 'stale-signature';

    await tool.prepareForSelection(makeToolContext({
      selectedObjectIds: ['path1'],
      objects: [obj],
    }));

    const overlay = tool.getOverlay();
    if (overlay.type !== 'node-edit') throw new Error('Expected node-edit overlay');
    expect(overlay.selectedTargets).toEqual([selectedTarget]);
    expect(overlay.primaryTarget).toEqual(selectedTarget);
  });

  it('getNodeCount returns 0 when no paths loaded', () => {
    expect(tool.getNodeCount()).toBe(0);
  });

  it('reset clears all state', () => {
    uiState.nodeSubMode = 'align';
    tool.reset();
    expect(tool.getOverlay()).toEqual({ type: 'none' });
    expect(tool.getNodeCount()).toBe(0);
    expect(uiState.setNodeSubMode).toHaveBeenCalledWith('select');
  });

  it('owns Escape while node editing so it returns to select submode', () => {
    uiState.nodeSubMode = 'trim';
    const event = {
      key: 'Escape',
      preventDefault: vi.fn(),
      stopImmediatePropagation: vi.fn(),
    } as unknown as KeyboardEvent;
    const ctx = makeToolContext();

    tool.onKeyDown(event, ctx);

    expect(event.preventDefault).toHaveBeenCalled();
    expect(event.stopImmediatePropagation).toHaveBeenCalled();
    expect(uiState.setNodeSubMode).toHaveBeenCalledWith('select');
    expect(ctx.requestRender).toHaveBeenCalled();
  });

  it('getCursor returns "default" for idle state', () => {
    expect(tool.getCursor()).toBe('default');
  });

  it('uses the last active open subpath for close path when no node is currently selected', async () => {
    const updatedObj = makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } });
    vi.mocked(vectorService.togglePathClosed).mockResolvedValueOnce(updatedObj);
    vi.mocked(vectorService.getEditablePath).mockResolvedValueOnce([
      { closed: false, nodes: [] },
      { closed: false, nodes: [] },
    ]);

    // @ts-expect-error accessing private field
    tool.objectId = 'path1';
    // @ts-expect-error accessing private field
    tool.editablePaths = [
      makeLineEditablePath(0, { x: 0, y: 0 }, { x: 10, y: 0 }),
      makeLineEditablePath(1, { x: 20, y: 0 }, { x: 30, y: 0 }),
    ];
    // @ts-expect-error accessing private field
    tool.activeSubpathIdx = 1;

    const ctx = makeToolContext();
    // @ts-expect-error accessing private method
    tool.handleCloseOpenClick(ctx);

    await vi.waitFor(() => {
      expect(vectorService.togglePathClosed).toHaveBeenCalledWith('path1', 1);
    });
  });

  it('does not open a closed subpath when there are no open paths to close', () => {
    // @ts-expect-error accessing private field
    tool.objectId = 'path1';
    // @ts-expect-error accessing private field
    tool.editablePaths = [
      { closed: true, nodes: [] },
      { closed: true, nodes: [] },
    ];
    // @ts-expect-error accessing private field
    tool.activeSubpathIdx = 0;

    const ctx = makeToolContext();
    // @ts-expect-error accessing private method
    tool.handleCloseOpenClick(ctx);

    expect(vectorService.togglePathClosed).not.toHaveBeenCalled();
    expect(ctx.setStatusMessage).toHaveBeenCalledWith('No open paths to close');
    expect(ctx.requestRender).toHaveBeenCalled();
  });

  it('closes an open subpath instead of opening the active closed subpath', async () => {
    const updatedObj = makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } });
    vi.mocked(vectorService.togglePathClosed).mockResolvedValueOnce(updatedObj);
    vi.mocked(vectorService.getEditablePath).mockResolvedValueOnce([
      { closed: true, nodes: [] },
      { closed: true, nodes: [] },
    ]);

    // @ts-expect-error accessing private field
    tool.objectId = 'path1';
    // @ts-expect-error accessing private field
    tool.editablePaths = [
      { closed: true, nodes: [] },
      makeLineEditablePath(1, { x: 20, y: 0 }, { x: 30, y: 0 }),
    ];
    // @ts-expect-error accessing private field
    tool.activeSubpathIdx = 0;

    const ctx = makeToolContext();
    // @ts-expect-error accessing private method
    tool.handleCloseOpenClick(ctx);

    await vi.waitFor(() => {
      expect(vectorService.togglePathClosed).toHaveBeenCalledWith('path1', 1);
    });
  });

  it('resets close path mode immediately before the async toggle resolves', () => {
    vi.mocked(vectorService.togglePathClosed).mockReturnValue(new Promise(() => {}));

    // @ts-expect-error accessing private field
    tool.objectId = 'path1';
    // @ts-expect-error accessing private field
    tool.editablePaths = [makeLineEditablePath(0, { x: 0, y: 0 }, { x: 10, y: 0 })];
    uiState.nodeSubMode = 'close_open';

    const ctx = makeToolContext();
    // @ts-expect-error accessing private method
    tool.handleCloseOpenClick(ctx);

    expect(uiState.setNodeSubMode).toHaveBeenCalledWith('select');
    expect(vectorService.togglePathClosed).toHaveBeenCalledWith('path1', 0);
  });

  it('resets auto-join mode immediately before the async join resolves', async () => {
    const closeAndJoin = vi.fn().mockReturnValue(new Promise(() => {}));
    useProjectStore.setState({ closeAndJoin });

    // @ts-expect-error accessing private field
    tool.objectId = 'path1';
    uiState.nodeSubMode = 'auto_join';

    const ctx = makeToolContext();
    // @ts-expect-error accessing private method
    tool.handleAutoJoinClick(ctx);

    expect(uiState.setNodeSubMode).toHaveBeenCalledWith('select');
    await vi.waitFor(() => {
      expect(closeAndJoin).toHaveBeenCalledWith(['path1'], 0.5, { warnIfOpen: false });
    });
  });

  it('auto-join uses the full current selection instead of only the active node path', async () => {
    const closeAndJoin = vi.fn().mockReturnValue(new Promise(() => {}));
    useProjectStore.setState({ closeAndJoin });

    // @ts-expect-error accessing private field
    tool.objectId = 'path1';

    const ctx = makeToolContext({ selectedObjectIds: ['path1', 'path2'] });
    // @ts-expect-error accessing private method
    tool.handleAutoJoinClick(ctx);

    await vi.waitFor(() => {
      expect(closeAndJoin).toHaveBeenCalledWith(['path1', 'path2'], 0.5, { warnIfOpen: false });
    });
  });

  it('waits for a pending node-position commit before auto-joining', async () => {
    const obj = primeStraightPathTool(tool);
    const pendingUpdate = deferred<ProjectObject>();
    const joinedObj = makeVectorPathObj('joined1', { min: { x: 0, y: 0 }, max: { x: 20, y: 0 } });
    const closeAndJoin = vi.fn().mockResolvedValue({ object: joinedObj, fullyClosed: true });
    const ctx = makeToolContext({ selectedObjectIds: ['path1'], objects: [obj] });
    const target: NodeSelectionTarget = {
      kind: 'node',
      nodeId: { subpath_idx: 0, command_idx: 1 },
    };

    useProjectStore.setState({
      selectedObjectIds: ['path1'],
      closeAndJoin,
    });
    // @ts-expect-error private state setup
    tool.selectedTargets = [target];
    // @ts-expect-error private state setup
    tool.primaryTarget = target;
    vi.mocked(vectorService.updateNodesBatch).mockReturnValueOnce(pendingUpdate.promise);

    tool.onKeyDown(
      { key: 'ArrowRight', preventDefault: vi.fn() } as unknown as KeyboardEvent,
      ctx,
    );
    tool.performImmediateAction('auto_join', ctx);

    expect(closeAndJoin).not.toHaveBeenCalled();

    pendingUpdate.resolve(obj);

    await vi.waitFor(() => {
      expect(closeAndJoin).toHaveBeenCalledWith(['path1'], 0.5, { warnIfOpen: false });
    });
  });

  it('waits for a pending delete-segment commit before auto-joining', async () => {
    const obj = primeStraightPathTool(tool);
    const pendingDelete = deferred<ProjectObject>();
    const closeAndJoin = vi.fn().mockResolvedValue({ object: obj, fullyClosed: true });
    const ctx = makeToolContext({ selectedObjectIds: ['path1'], objects: [obj] });
    useProjectStore.setState({
      selectedObjectIds: ['path1'],
      closeAndJoin,
    });
    vi.mocked(vectorService.deleteSegment).mockReturnValueOnce(pendingDelete.promise);
    vi.mocked(vectorService.getEditablePath).mockResolvedValue([
      makeLineEditablePath(0, { x: 0, y: 0 }, { x: 10, y: 0 }),
    ]);

    // @ts-expect-error private method test
    tool.deleteSegmentByHit({ nodeId: { subpath_idx: 0, command_idx: 1 }, t: 0.5 }, ctx);
    // @ts-expect-error private method test
    tool.handleAutoJoinClick(ctx);

    expect(closeAndJoin).not.toHaveBeenCalled();

    pendingDelete.resolve(obj);

    await vi.waitFor(() => {
      expect(closeAndJoin).toHaveBeenCalledWith(['path1'], 0.5, { warnIfOpen: false });
    });
  });

  it('flushes locally moved node edits before auto-joining when no commit is pending', async () => {
    const obj = primeStraightPathTool(tool);
    const pendingUpdate = deferred<ProjectObject>();
    const closeAndJoin = vi.fn().mockResolvedValue({ object: obj, fullyClosed: false });
    const ctx = makeToolContext({ selectedObjectIds: ['path1'], objects: [obj] });
    const target: NodeSelectionTarget = {
      kind: 'node',
      nodeId: { subpath_idx: 0, command_idx: 1 },
    };

    useProjectStore.setState({ closeAndJoin });
    // @ts-expect-error private state setup
    tool.selectedTargets = [target];
    // @ts-expect-error private state setup
    tool.primaryTarget = target;
    // @ts-expect-error private state setup
    tool.editablePaths[0].nodes[1].position = { x: 9.75, y: 0 };
    // @ts-expect-error private state setup
    tool.localNodeDirty = true;
    vi.mocked(vectorService.updateNodesBatch).mockReturnValueOnce(pendingUpdate.promise);

    tool.performImmediateAction('auto_join', ctx);

    expect(vectorService.updateNodesBatch).toHaveBeenCalledWith('path1', [
      {
        node_id: { subpath_idx: 0, command_idx: 1 },
        x: 9.75,
        y: 0,
        handle_type: null,
      },
    ]);
    expect(closeAndJoin).not.toHaveBeenCalled();

    pendingUpdate.resolve(obj);

    await vi.waitFor(() => {
      expect(closeAndJoin).toHaveBeenCalledWith(['path1'], 0.5, { warnIfOpen: false });
    });
  });

  it('does not report auto-join complete when the store action produces no result', async () => {
    const closeAndJoin = vi.fn().mockResolvedValue(null);
    useProjectStore.setState({ closeAndJoin });

    // @ts-expect-error accessing private field
    tool.objectId = 'path1';

    const ctx = makeToolContext();
    // @ts-expect-error accessing private method
    tool.handleAutoJoinClick(ctx);

    await vi.waitFor(() => {
      expect(closeAndJoin).toHaveBeenCalledWith(['path1'], 0.5, { warnIfOpen: false });
    });
    expect(ctx.setStatusMessage).not.toHaveBeenCalledWith('Auto-Join complete');
    expect(ctx.requestRender).toHaveBeenCalled();
  });

  it('requests a canvas render after auto-join reloads the joined editable path', async () => {
    const joinedObj = makeVectorPathObj('joined1', { min: { x: 0, y: 0 }, max: { x: 20, y: 20 } });
    const closeAndJoin = vi.fn().mockImplementation(async () => {
      useProjectStore.setState({
        project: { objects: [joinedObj] } as Project,
        selectedObjectIds: ['joined1'],
      });
      return { object: joinedObj, fullyClosed: true };
    });
    useProjectStore.setState({ closeAndJoin });
    vi.mocked(vectorService.getEditablePath).mockResolvedValue([
      {
        closed: true,
        nodes: [
          {
            id: { subpath_idx: 0, command_idx: 0 },
            position: { x: 0, y: 0 },
            handle_in: null,
            handle_out: null,
            node_type: 'corner',
          },
          {
            id: { subpath_idx: 0, command_idx: 1 },
            position: { x: 20, y: 20 },
            handle_in: null,
            handle_out: null,
            node_type: 'corner',
          },
        ],
      },
    ]);
    // @ts-expect-error accessing private field
    tool.objectId = 'path1';

    const ctx = makeToolContext({ selectedObjectIds: ['path1'] });
    // @ts-expect-error accessing private method
    tool.handleAutoJoinClick(ctx);

    await vi.waitFor(() => {
      expect(vectorService.getEditablePath).toHaveBeenCalledWith('joined1');
    });
    expect(ctx.requestRender).toHaveBeenCalled();
    expect(ctx.setStatusMessage).toHaveBeenCalledWith('Auto-Join complete');
  });

  it('immediate close path action runs the one-shot close without a canvas click', () => {
    vi.mocked(vectorService.togglePathClosed).mockReturnValue(new Promise(() => {}));

    // @ts-expect-error accessing private field
    tool.objectId = 'path1';
    // @ts-expect-error accessing private field
    tool.editablePaths = [makeLineEditablePath(0, { x: 0, y: 0 }, { x: 10, y: 0 })];
    uiState.nodeSubMode = 'close_open';

    const ctx = makeToolContext();
    tool.performImmediateAction('close_open', ctx);

    expect(uiState.setNodeSubMode).toHaveBeenCalledWith('select');
    expect(vectorService.togglePathClosed).toHaveBeenCalledWith('path1', 0);
  });

  it('updates hovered segment when only t changes on the same edge', () => {
    const ctx = makeToolContext();
    uiState.nodeSubMode = 'insert';
    // @ts-expect-error accessing private field
    tool.hoveredSegment = {
      nodeId: { subpath_idx: 0, command_idx: 1 },
      t: 0.2,
    };
    // @ts-expect-error accessing private method
    tool.hitTestSegment = vi.fn().mockReturnValue({
      nodeId: { subpath_idx: 0, command_idx: 1 },
      t: 0.7,
    });

    tool.onMouseMove(makeMouseEvent(), ctx);

    // @ts-expect-error accessing private field
    expect(tool.hoveredSegment).toEqual({
      nodeId: { subpath_idx: 0, command_idx: 1 },
      t: 0.7,
    });
    expect(ctx.requestRender).toHaveBeenCalled();
  });

  it('insert midpoint submode resolves the segment at click time', () => {
    const obj = primeStraightPathTool(tool);
    const ctx = makeToolContext({
      selectedObjectIds: ['path1'],
      objects: [obj],
      vp: originVp,
    });
    uiState.nodeSubMode = 'insert_midpoint';

    tool.onMouseDown(makeMouseEvent({ screenX: 410, screenY: 300, worldX: 5, worldY: 0 }), ctx);

    expect(vectorService.insertNode).toHaveBeenCalledWith('path1', 0, 1, 0.5);
  });

  it('hit-tests imported quadratic segments using their true curve', () => {
    const obj = makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 10, y: 5 } });
    const ctx = makeToolContext({ selectedObjectIds: ['path1'], objects: [obj], vp: originVp });
    // @ts-expect-error private state setup
    tool.objectId = 'path1';
    // @ts-expect-error private state setup
    tool.objectBounds = obj.bounds;
    // @ts-expect-error private state setup
    tool.pathBBox = { minX: 0, minY: 0, maxX: 10, maxY: 5, width: 10, height: 5 };
    // @ts-expect-error private state setup
    tool.editablePaths = [{
      closed: false,
      nodes: [
        { id: { subpath_idx: 0, command_idx: 0 }, incoming_segment: 'move', position: { x: 0, y: 0 }, handle_in: null, handle_out: { x: 5, y: 10 }, node_type: 'corner' },
        { id: { subpath_idx: 0, command_idx: 1 }, incoming_segment: 'quadratic', position: { x: 10, y: 0 }, handle_in: { x: 5, y: 10 }, handle_out: null, node_type: 'corner' },
      ],
    }];
    uiState.nodeSubMode = 'insert';
    const screen = worldToScreen({ x: 5, y: 5 }, originVp);

    tool.onMouseDown(makeMouseEvent({ screenX: screen.x, screenY: screen.y, worldX: 5, worldY: 5 }), ctx);

    expect(vectorService.insertNode).toHaveBeenCalledWith(
      'path1',
      0,
      1,
      expect.closeTo(0.5, 1),
    );
  });

  it('midpoint toolbar one-click action still uses the cached hovered segment', () => {
    const obj = primeStraightPathTool(tool);
    const ctx = makeToolContext({ selectedObjectIds: ['path1'], objects: [obj], vp: originVp });
    // @ts-expect-error private state setup
    tool.hoveredSegment = { nodeId: { subpath_idx: 0, command_idx: 1 }, t: 0.25 };

    tool.performImmediateAction('midpoint', ctx);

    expect(vectorService.insertNode).toHaveBeenCalledWith('path1', 0, 1, 0.5);
  });

  it('trim and extend submodes resolve click-time targets', () => {
    const obj = primeStraightPathTool(tool);
    const ctx = makeToolContext({ selectedObjectIds: ['path1'], objects: [obj], vp: originVp });

    uiState.nodeSubMode = 'trim';
    tool.onMouseDown(makeMouseEvent({ screenX: 410, screenY: 300, worldX: 5, worldY: 0 }), ctx);
    expect(vectorService.trimSegmentToIntersection).toHaveBeenCalledWith('path1', 0, 1, 5, 0);

    uiState.nodeSubMode = 'extend';
    tool.onMouseDown(makeMouseEvent({ screenX: 420, screenY: 300, worldX: 10, worldY: 0 }), ctx);
    expect(vectorService.extendEndpointToIntersection).toHaveBeenCalledWith(
      'path1',
      { subpath_idx: 0, command_idx: 1 },
    );
  });

  it('switches the active editable object when clicking another selected vector path', async () => {
    const top = makeVectorPathObj('top', { min: { x: 0, y: -2 }, max: { x: 10, y: 2 } });
    const bottom = makeVectorPathObj('bottom', { min: { x: 0, y: 18 }, max: { x: 10, y: 22 } });
    const ctx = makeToolContext({
      selectedObjectIds: ['top', 'bottom'],
      objects: [top, bottom],
      vp: originVp,
    });
    // @ts-expect-error private state setup
    tool.objectId = 'top';
    // @ts-expect-error private state setup
    tool.objectBounds = top.bounds;
    // @ts-expect-error private state setup
    tool.pathBBox = { minX: 0, minY: 0, maxX: 10, maxY: 0, width: 10, height: 0 };
    // @ts-expect-error private state setup
    tool.editablePaths = [makeLineEditablePath(0, { x: 0, y: 0 }, { x: 10, y: 0 })];
    vi.mocked(vectorService.getEditablePath).mockResolvedValueOnce([
      makeLineEditablePath(0, { x: 0, y: 20 }, { x: 10, y: 20 }),
    ]);
    uiState.nodeSubMode = 'delete_segment';

    tool.onMouseDown(makeMouseEvent({ screenX: 410, screenY: 340, worldX: 5, worldY: 20 }), ctx);

    await vi.waitFor(() => {
      expect(vectorService.getEditablePath).toHaveBeenCalledWith('bottom');
      expect(vectorService.deleteSegment).toHaveBeenCalledWith('bottom', 0, 1);
    });
  });

  it('select-mode segment clicks remember the clicked subpath for path-level actions', () => {
    const obj = makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 10, y: 20 } });
    const ctx = makeToolContext({
      selectedObjectIds: ['path1'],
      objects: [obj],
      vp: originVp,
    });
    // @ts-expect-error private state setup
    tool.objectId = 'path1';
    // @ts-expect-error private state setup
    tool.objectBounds = obj.bounds;
    // @ts-expect-error private state setup
    tool.pathBBox = { minX: 0, minY: 0, maxX: 10, maxY: 20, width: 10, height: 20 };
    // @ts-expect-error private state setup
    tool.editablePaths = [
      makeLineEditablePath(0, { x: 0, y: 0 }, { x: 10, y: 0 }),
      makeLineEditablePath(1, { x: 0, y: 20 }, { x: 10, y: 20 }),
    ];

    tool.onMouseDown(makeMouseEvent({ screenX: 410, screenY: 340, worldX: 5, worldY: 20 }), ctx);

    // @ts-expect-error private state read
    expect(tool.activeSubpathIdx).toBe(1);
  });

  it('align submode rotates all selected objects around the clicked segment world midpoint', () => {
    const obj = makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 8, y: 6 } });
    const rotateObjectsAndBakeActivePath = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ rotateObjectsAndBakeActivePath });
    const zoomedVp: ViewportParams = {
      offset: { x: -12, y: 8 },
      zoom: 250,
      canvasWidth: 800,
      canvasHeight: 600,
    };
    const ctx = makeToolContext({
      selectedObjectIds: ['path1', 'other1'],
      objects: [obj],
      vp: zoomedVp,
    });
    // @ts-expect-error private state setup
    tool.objectId = 'path1';
    // @ts-expect-error private state setup
    tool.objectBounds = { min: { x: 0, y: 0 }, max: { x: 8, y: 6 } };
    // @ts-expect-error private state setup
    tool.pathBBox = { minX: 0, minY: 0, maxX: 8, maxY: 6, width: 8, height: 6 };
    // @ts-expect-error private state setup
    tool.editablePaths = [{
      closed: false,
      nodes: [
        {
          id: { subpath_idx: 0, command_idx: 0 },
          position: { x: 0, y: 0 },
          handle_in: null,
          handle_out: null,
          node_type: 'corner',
        },
        {
          id: { subpath_idx: 0, command_idx: 1 },
          position: { x: 8, y: 6 },
          handle_in: null,
          handle_out: null,
          node_type: 'corner',
        },
      ],
    }];
    uiState.nodeSubMode = 'align';
    const screenPt = worldToScreen({ x: 4, y: 3 }, zoomedVp);

    tool.onMouseDown(makeMouseEvent({ screenX: screenPt.x, screenY: screenPt.y, worldX: 4, worldY: 3 }), ctx);

    expect(rotateObjectsAndBakeActivePath).toHaveBeenCalledWith(
      ['path1', 'other1'],
      expect.closeTo(8.130102354, 6),
      { x: 4, y: 3 },
      'path1',
    );
  });

  it('keyboard hover actions insert, delete segment, break, and convert node corner', () => {
    const obj = primeStraightPathTool(tool);
    const ctx = makeToolContext({ selectedObjectIds: ['path1'], objects: [obj], vp: originVp });
    // @ts-expect-error private state setup
    tool.hoveredSegment = { nodeId: { subpath_idx: 0, command_idx: 1 }, t: 0.25 };

    tool.onKeyDown({ key: 'i' } as KeyboardEvent, ctx);
    expect(vectorService.insertNode).toHaveBeenCalledWith('path1', 0, 1, 0.25);

    tool.onKeyDown({ key: 'd' } as KeyboardEvent, ctx);
    expect(vectorService.deleteSegment).toHaveBeenCalledWith('path1', 0, 1);

    // @ts-expect-error private state setup
    tool.hoveredSegment = null;
    // @ts-expect-error private state setup
    tool.hoveredEndpoint = { subpath_idx: 0, command_idx: 1 };

    tool.onKeyDown({ key: 'b' } as KeyboardEvent, ctx);
    expect(vectorService.breakPathAtNode).toHaveBeenCalledWith('path1', 0, 1);

    tool.onKeyDown({ key: 'c' } as KeyboardEvent, ctx);
    expect(vectorService.setNodeType).toHaveBeenCalledWith('path1', 0, 1, 'corner');
  });

  it('keyboard S converts hovered straight segment to curve and L converts hovered curve to line', () => {
    const obj = primeStraightPathTool(tool);
    const ctx = makeToolContext({ selectedObjectIds: ['path1'], objects: [obj], vp: originVp });
    // @ts-expect-error private state setup
    tool.hoveredSegment = { nodeId: { subpath_idx: 0, command_idx: 1 }, t: 0.5 };

    tool.onKeyDown({ key: 's' } as KeyboardEvent, ctx);
    expect(vectorService.convertSegmentToCurve).toHaveBeenCalledWith('path1', 0, 1);

    // @ts-expect-error private state setup
    tool.editablePaths[0].nodes[0].handle_out = { x: 3, y: 0 };
    // @ts-expect-error private state setup
    tool.editablePaths[0].nodes[1].handle_in = { x: 7, y: 0 };

    tool.onKeyDown({ key: 'l' } as KeyboardEvent, ctx);
    expect(vectorService.convertSegmentToLine).toHaveBeenCalledWith('path1', 0, 1);
  });

  it('keeps a smoothed node selected after reload so generated handles stay visible', async () => {
    const obj = makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 20, y: 0 } });
    const ctx = makeToolContext({ selectedObjectIds: ['path1'], objects: [obj], vp: originVp });
    // @ts-expect-error private state setup
    tool.objectId = 'path1';
    // @ts-expect-error private state setup
    tool.objectBounds = { min: { x: 0, y: 0 }, max: { x: 20, y: 0 } };
    // @ts-expect-error private state setup
    tool.pathBBox = { minX: 0, minY: 0, maxX: 20, maxY: 0, width: 20, height: 0 };
    // @ts-expect-error private state setup
    tool.editablePaths = [{
      closed: false,
      nodes: [
        { id: { subpath_idx: 0, command_idx: 0 }, position: { x: 0, y: 0 }, handle_in: null, handle_out: null, node_type: 'corner' },
        { id: { subpath_idx: 0, command_idx: 1 }, position: { x: 10, y: 0 }, handle_in: null, handle_out: null, node_type: 'corner' },
        { id: { subpath_idx: 0, command_idx: 2 }, position: { x: 20, y: 0 }, handle_in: null, handle_out: null, node_type: 'corner' },
      ],
    }];
    // @ts-expect-error private state setup
    tool.hoveredEndpoint = { subpath_idx: 0, command_idx: 1 };
    vi.mocked(vectorService.getEditablePath).mockResolvedValueOnce([{
      closed: false,
      nodes: [
        { id: { subpath_idx: 0, command_idx: 0 }, position: { x: 0, y: 0 }, handle_in: null, handle_out: { x: 3, y: 0 }, node_type: 'corner' },
        { id: { subpath_idx: 0, command_idx: 1 }, position: { x: 10, y: 0 }, handle_in: { x: 7, y: 0 }, handle_out: { x: 13, y: 0 }, node_type: 'smooth' },
        { id: { subpath_idx: 0, command_idx: 2 }, position: { x: 20, y: 0 }, handle_in: { x: 17, y: 0 }, handle_out: null, node_type: 'corner' },
      ],
    }]);

    tool.onKeyDown({ key: 's' } as KeyboardEvent, ctx);

    await vi.waitFor(() => {
      expect(vectorService.getEditablePath).toHaveBeenCalledWith('path1');
    });
    const overlay = tool.getOverlay();
    if (overlay.type !== 'node-edit') throw new Error('Expected node-edit overlay');
    expect(overlay.selectedTargets).toEqual([
      { kind: 'node', nodeId: { subpath_idx: 0, command_idx: 1 } },
    ]);
    expect(overlay.paths[0].nodes[1].handle_in).toEqual({ x: 7, y: 0 });
    expect(overlay.paths[0].nodes[1].handle_out).toEqual({ x: 13, y: 0 });
  });

  it('selects both endpoints after converting a straight segment to a curve', async () => {
    const obj = primeStraightPathTool(tool);
    const ctx = makeToolContext({ selectedObjectIds: ['path1'], objects: [obj], vp: originVp });
    // @ts-expect-error private state setup
    tool.hoveredSegment = { nodeId: { subpath_idx: 0, command_idx: 1 }, t: 0.5 };
    vi.mocked(vectorService.getEditablePath).mockResolvedValueOnce([{
      closed: false,
      nodes: [
        { id: { subpath_idx: 0, command_idx: 0 }, position: { x: 0, y: 0 }, handle_in: null, handle_out: { x: 3, y: 0 }, node_type: 'corner' },
        { id: { subpath_idx: 0, command_idx: 1 }, position: { x: 10, y: 0 }, handle_in: { x: 7, y: 0 }, handle_out: null, node_type: 'corner' },
      ],
    }]);

    tool.onKeyDown({ key: 's' } as KeyboardEvent, ctx);

    await vi.waitFor(() => {
      expect(vectorService.getEditablePath).toHaveBeenCalledWith('path1');
    });
    const overlay = tool.getOverlay();
    if (overlay.type !== 'node-edit') throw new Error('Expected node-edit overlay');
    expect(overlay.selectedTargets).toEqual([
      { kind: 'node', nodeId: { subpath_idx: 0, command_idx: 0 } },
      { kind: 'node', nodeId: { subpath_idx: 0, command_idx: 1 } },
    ]);
  });

  it('keeps sibling snap available on the same path while excluding the dragged node itself', () => {
    const ctx = makeToolContext({
      selectedObjectIds: ['path1'],
      objects: [makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 10, y: 0 } })],
      snapEnabled: true,
      snapToObjects: true,
    });
    // @ts-expect-error private state setup
    tool.objectId = 'path1';
    // @ts-expect-error private state setup
    tool.objectBounds = { min: { x: 0, y: 0 }, max: { x: 10, y: 0 } };
    // @ts-expect-error private state setup
    tool.pathBBox = { minX: 0, minY: 0, maxX: 10, maxY: 0, width: 10, height: 0 };
    // @ts-expect-error private state setup
    tool.editablePaths = [{
      closed: false,
      nodes: [
        {
          id: { subpath_idx: 0, command_idx: 0 },
          position: { x: 0, y: 0 },
          handle_in: null,
          handle_out: null,
          node_type: 'corner',
        },
        {
          id: { subpath_idx: 0, command_idx: 1 },
          position: { x: 10, y: 0 },
          handle_in: null,
          handle_out: null,
          node_type: 'corner',
        },
      ],
    }];
    // @ts-expect-error private state setup
    tool.selectedTargets = [{ kind: 'node', nodeId: { subpath_idx: 0, command_idx: 0 } }];
    // @ts-expect-error private state setup
    tool.primaryTarget = { kind: 'node', nodeId: { subpath_idx: 0, command_idx: 0 } };
    // @ts-expect-error private state setup
    tool.state = {
      type: 'dragging',
      target: { kind: 'node', nodeId: { subpath_idx: 0, command_idx: 0 } },
      startWorld: { x: 0, y: 0 },
      initialPoints: [{
        target: { kind: 'node', nodeId: { subpath_idx: 0, command_idx: 0 } },
        world: { x: 0, y: 0 },
      }],
      excludedPoints: [{ x: 0, y: 0 }],
      preferredTargetKey: null,
      handleReach: 1,
    };

    vi.mocked(resolveCanvasPointerSnap).mockImplementation((args) => {
      expect(args.excludedPoints).toEqual([{ x: 0, y: 0 }]);
      return {
        snapped: { x: 10, y: 0 },
        nextPreferredTargetKey: 'path1:pt:1',
      };
    });

    tool.onMouseMove(makeMouseEvent({ screenX: 230, screenY: 200, worldX: 6, worldY: 0 }), ctx);

    // @ts-expect-error private helper access
    const moved = tool.findNode({ subpath_idx: 0, command_idx: 0 });
    expect(moved).not.toBeNull();
    expect(moved!.position.x).toBe(10);
  });

  it('shift-click on a second node adds it to selectedTargets without clearing the first', () => {
    const obj = makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 10, y: 0 } });
    const ctx = makeToolContext({
      selectedObjectIds: ['path1'],
      objects: [obj],
      // Origin viewport so worldToScreen(p) = (p.x * 2 + 400, p.y * 2 + 300).
      vp: { offset: { x: 0, y: 0 }, zoom: 100, canvasWidth: 800, canvasHeight: 600 },
    });
    // @ts-expect-error private state setup
    tool.objectId = 'path1';
    // @ts-expect-error private state setup
    tool.objectBounds = { min: { x: 0, y: 0 }, max: { x: 10, y: 0 } };
    // @ts-expect-error private state setup
    tool.pathBBox = { minX: 0, minY: 0, maxX: 10, maxY: 0, width: 10, height: 0 };
    // @ts-expect-error private state setup
    tool.editablePaths = [{
      closed: false,
      nodes: [
        {
          id: { subpath_idx: 0, command_idx: 0 },
          position: { x: 0, y: 0 },
          handle_in: null,
          handle_out: null,
          node_type: 'corner',
        },
        {
          id: { subpath_idx: 0, command_idx: 1 },
          position: { x: 10, y: 0 },
          handle_in: null,
          handle_out: null,
          node_type: 'corner',
        },
      ],
    }];

    // First click selects node 0 (no shift). World (0,0) → screen (400, 300).
    tool.onMouseDown(makeMouseEvent({ screenX: 400, screenY: 300, worldX: 0, worldY: 0 }), ctx);
    // @ts-expect-error private state read
    expect(tool.selectedTargets).toHaveLength(1);
    // @ts-expect-error private state read
    expect(tool.selectedTargets[0].nodeId.command_idx).toBe(0);

    // Shift-click adds node 1 without dropping node 0. World (10,0) → screen (420, 300).
    tool.onMouseDown(
      makeMouseEvent({ screenX: 420, screenY: 300, worldX: 10, worldY: 0, shiftKey: true }),
      ctx,
    );
    // @ts-expect-error private state read
    expect(tool.selectedTargets).toHaveLength(2);
    // @ts-expect-error private state read
    const cmdIdxs = tool.selectedTargets.map((t: { nodeId: NodeId }) => t.nodeId.command_idx).sort();
    expect(cmdIdxs).toEqual([0, 1]);
  });

  it.each(['box', 'lasso'])('includes the release point in a fast node %s', (mode) => {
    const obj = primeThreeNodePathTool(tool);
    const ctx = makeToolContext({ selectedObjectIds: [obj.id], objects: [obj], vp: originVp });
    const at = (screenX: number, screenY: number) => makeMouseEvent({ screenX, screenY, altKey: mode === 'box' });
    tool.onMouseDown(at(390, 290), ctx);
    if (mode === 'lasso') {
      tool.onMouseMove(at(430, 290), ctx);
      tool.onMouseMove(at(430, 310), ctx);
      tool.onMouseUp(at(390, 310), ctx);
    } else {
      tool.onMouseUp(at(430, 310), ctx);
    }
    expect(tool.getOverlay()).toMatchObject({ selectedTargets: [
      { nodeId: { command_idx: 0 } }, { nodeId: { command_idx: 1 } },
    ] });
  });

  it('freehand lasso selects enclosed nodes by default', () => {
    const obj = primeThreeNodePathTool(tool);
    const ctx = makeToolContext({
      selectedObjectIds: ['path1'],
      objects: [obj],
      vp: originVp,
    });

    tool.onMouseDown(makeMouseEvent({ screenX: 390, screenY: 290 }), ctx);
    tool.onMouseMove(makeMouseEvent({ screenX: 430, screenY: 290 }), ctx);
    tool.onMouseMove(makeMouseEvent({ screenX: 430, screenY: 310 }), ctx);
    tool.onMouseMove(makeMouseEvent({ screenX: 390, screenY: 310 }), ctx);

    const overlay = tool.getOverlay();
    if (overlay.type !== 'node-edit') throw new Error('Expected node-edit overlay');
    expect(overlay.selectionLasso?.points).toEqual([
      { x: 390, y: 290 },
      { x: 430, y: 290 },
      { x: 430, y: 310 },
      { x: 390, y: 310 },
    ]);

    tool.onMouseUp(makeMouseEvent({ screenX: 390, screenY: 310 }), ctx);

    // @ts-expect-error private state read
    const cmdIdxs = tool.selectedTargets.map((t: { nodeId: NodeId }) => t.nodeId.command_idx).sort();
    expect(cmdIdxs).toEqual([0, 1]);
  });

  it('shift-lasso adds enclosed nodes to the existing node selection', () => {
    const obj = primeThreeNodePathTool(tool);
    const ctx = makeToolContext({
      selectedObjectIds: ['path1'],
      objects: [obj],
      vp: originVp,
    });
    // @ts-expect-error private state setup
    tool.selectedTargets = [{ kind: 'node', nodeId: { subpath_idx: 0, command_idx: 2 } }];
    // @ts-expect-error private state setup
    tool.primaryTarget = { kind: 'node', nodeId: { subpath_idx: 0, command_idx: 2 } };

    tool.onMouseDown(makeMouseEvent({ screenX: 390, screenY: 290, shiftKey: true }), ctx);
    tool.onMouseMove(makeMouseEvent({ screenX: 430, screenY: 290, shiftKey: true }), ctx);
    tool.onMouseMove(makeMouseEvent({ screenX: 430, screenY: 310, shiftKey: true }), ctx);
    tool.onMouseMove(makeMouseEvent({ screenX: 390, screenY: 310, shiftKey: true }), ctx);
    tool.onMouseUp(makeMouseEvent({ screenX: 390, screenY: 310, shiftKey: true }), ctx);

    // @ts-expect-error private state read
    const cmdIdxs = tool.selectedTargets.map((t: { nodeId: NodeId }) => t.nodeId.command_idx).sort();
    expect(cmdIdxs).toEqual([0, 1, 2]);
  });

  it('Option/Alt-drag uses the directional box selector', () => {
    const obj = primeThreeNodePathTool(tool);
    const ctx = makeToolContext({
      selectedObjectIds: ['path1'],
      objects: [obj],
      vp: originVp,
    });

    tool.onMouseDown(makeMouseEvent({ screenX: 380, screenY: 280, altKey: true }), ctx);
    tool.onMouseMove(makeMouseEvent({ screenX: 430, screenY: 310, altKey: true }), ctx);

    const overlay = tool.getOverlay();
    if (overlay.type !== 'node-edit') throw new Error('Expected node-edit overlay');
    expect(overlay.selectionRect).toMatchObject({
      startScreen: { x: 380, y: 280 },
      endScreen: { x: 430, y: 310 },
    });

    tool.onMouseUp(makeMouseEvent({ screenX: 430, screenY: 310, altKey: true }), ctx);

    // @ts-expect-error private state read
    const cmdIdxs = tool.selectedTargets.map((t: { nodeId: NodeId }) => t.nodeId.command_idx).sort();
    expect(cmdIdxs).toEqual([0, 1]);
  });

  it('drags a fully selected closed island from its filled interior', async () => {
    const obj = makeVectorPathObj('path1', {
      min: { x: 0, y: 0 },
      max: { x: 20, y: 20 },
    });
    const ctx = makeToolContext({
      selectedObjectIds: ['path1'],
      objects: [obj],
      layers: [{ id: 'layer1', enabled: true, operation: 'fill' }],
    });
    const nodes = [
      { id: { subpath_idx: 0, command_idx: 0 }, position: { x: 0, y: 0 }, handle_in: null, handle_out: null, node_type: 'corner' as const },
      { id: { subpath_idx: 0, command_idx: 1 }, position: { x: 20, y: 0 }, handle_in: null, handle_out: null, node_type: 'corner' as const },
      { id: { subpath_idx: 0, command_idx: 2 }, position: { x: 20, y: 20 }, handle_in: null, handle_out: null, node_type: 'corner' as const },
      { id: { subpath_idx: 0, command_idx: 3 }, position: { x: 0, y: 20 }, handle_in: null, handle_out: null, node_type: 'corner' as const },
    ];
    // @ts-expect-error private state setup
    tool.objectId = 'path1';
    // @ts-expect-error private state setup
    tool.objectBounds = { min: { x: 0, y: 0 }, max: { x: 20, y: 20 } };
    // @ts-expect-error private state setup
    tool.pathBBox = { minX: 0, minY: 0, maxX: 20, maxY: 20, width: 20, height: 20 };
    // @ts-expect-error private state setup
    tool.editablePaths = [{ closed: true, nodes }];
    // @ts-expect-error private state setup
    tool.selectedTargets = nodes.map((node) => ({ kind: 'node', nodeId: node.id }));
    // @ts-expect-error private state setup
    tool.primaryTarget = { kind: 'node', nodeId: nodes[3].id };

    const startWorld = { x: 10, y: 10 };
    const endWorld = { x: 17, y: 10 };
    const startScreen = worldToScreen(startWorld, ctx.vp);
    const endScreen = worldToScreen(endWorld, ctx.vp);
    tool.onMouseDown(makeMouseEvent({
      screenX: startScreen.x,
      screenY: startScreen.y,
      worldX: startWorld.x,
      worldY: startWorld.y,
    }), ctx);
    tool.onMouseMove(makeMouseEvent({
      screenX: endScreen.x,
      screenY: endScreen.y,
      worldX: endWorld.x,
      worldY: endWorld.y,
    }), ctx);

    // @ts-expect-error private state read
    expect(tool.editablePaths[0].nodes.map((node: { position: { x: number } }) => node.position.x))
      .toEqual([7, 27, 27, 7]);

    vi.mocked(vectorService.updateNodesBatch).mockResolvedValue(obj);
    tool.onMouseUp(makeMouseEvent({
      screenX: endScreen.x,
      screenY: endScreen.y,
      worldX: endWorld.x,
      worldY: endWorld.y,
    }), ctx);
    await vi.waitFor(() => expect(vectorService.updateNodesBatch).toHaveBeenCalledTimes(1));
  });

  it('does not drag a filled compound-path hole', () => {
    const obj = makeVectorPathObj('path1', {
      min: { x: 0, y: 0 },
      max: { x: 20, y: 20 },
    });
    const ctx = makeToolContext({
      selectedObjectIds: ['path1'],
      objects: [obj],
      layers: [{ id: 'layer1', enabled: true, operation: 'fill' }],
    });
    const square = (subpath_idx: number, min: number, max: number): EditablePath => ({
      closed: true,
      nodes: [
        { id: { subpath_idx, command_idx: 0 }, position: { x: min, y: min }, handle_in: null, handle_out: null, node_type: 'corner' },
        { id: { subpath_idx, command_idx: 1 }, position: { x: max, y: min }, handle_in: null, handle_out: null, node_type: 'corner' },
        { id: { subpath_idx, command_idx: 2 }, position: { x: max, y: max }, handle_in: null, handle_out: null, node_type: 'corner' },
        { id: { subpath_idx, command_idx: 3 }, position: { x: min, y: max }, handle_in: null, handle_out: null, node_type: 'corner' },
      ],
    });
    const paths = [square(0, 0, 20), square(1, 2, 18)];
    // @ts-expect-error private state setup
    tool.objectId = 'path1';
    // @ts-expect-error private state setup
    tool.objectBounds = { min: { x: 0, y: 0 }, max: { x: 20, y: 20 } };
    // @ts-expect-error private state setup
    tool.pathBBox = { minX: 0, minY: 0, maxX: 20, maxY: 20, width: 20, height: 20 };
    // @ts-expect-error private state setup
    tool.editablePaths = paths;
    // @ts-expect-error private state setup
    tool.selectedTargets = paths.flatMap((path) =>
      path.nodes.map((node) => ({ kind: 'node', nodeId: node.id })),
    );

    const holeWorld = { x: 10, y: 10 };
    const holeScreen = worldToScreen(holeWorld, ctx.vp);
    tool.onMouseDown(makeMouseEvent({
      screenX: holeScreen.x,
      screenY: holeScreen.y,
      worldX: holeWorld.x,
      worldY: holeWorld.y,
    }), ctx);

    // @ts-expect-error private state read
    expect(tool.state.type).toBe('lasso');
  });

  it('Ctrl/Cmd+A selects every editable node', () => {
    const obj = primeThreeNodePathTool(tool);
    const ctx = makeToolContext({
      selectedObjectIds: ['path1'],
      objects: [obj],
    });
    const preventDefault = vi.fn();
    const stopImmediatePropagation = vi.fn();

    tool.onKeyDown({
      key: 'a',
      metaKey: true,
      preventDefault,
      stopImmediatePropagation,
    } as unknown as KeyboardEvent, ctx);

    expect(preventDefault).toHaveBeenCalled();
    expect(stopImmediatePropagation).toHaveBeenCalled();
    // @ts-expect-error private state read
    const cmdIdxs = tool.selectedTargets.map((t: { nodeId: NodeId }) => t.nodeId.command_idx).sort();
    expect(cmdIdxs).toEqual([0, 1, 2]);
  });

  it('copies selected nodes to the OS clipboard instead of copying the object', async () => {
    const obj = primeThreeNodePathTool(tool);
    const ctx = makeToolContext({ selectedObjectIds: ['path1'], objects: [obj] });
    // @ts-expect-error private state setup
    tool.selectedTargets = [{ kind: 'node', nodeId: { subpath_idx: 0, command_idx: 1 } }];

    tool.onKeyDown({
      key: 'c',
      metaKey: true,
      ctrlKey: false,
      preventDefault: vi.fn(),
      stopImmediatePropagation: vi.fn(),
    } as unknown as KeyboardEvent, ctx);

    await vi.waitFor(() => expect(writeNodeClipboard).toHaveBeenCalledTimes(1));
    expect(vectorService.copyNodes).toHaveBeenCalledWith(
      'path1',
      [{ subpath_idx: 0, command_idx: 1 }],
    );
  });

  it('leaves unrelated Cmd/Ctrl shortcuts to the application command layer', () => {
    const obj = primeThreeNodePathTool(tool);
    const ctx = makeToolContext({ selectedObjectIds: ['path1'], objects: [obj] });

    tool.onKeyDown({ key: 's', metaKey: true, ctrlKey: false } as KeyboardEvent, ctx);

    expect(uiState.setNodeSubMode).not.toHaveBeenCalled();
    expect(vectorService.setNodeType).not.toHaveBeenCalled();
  });

  it('Delete removes all selected nodes through the batch command', () => {
    const obj = primeThreeNodePathTool(tool);
    const ctx = makeToolContext({
      selectedObjectIds: ['path1'],
      objects: [obj],
    });
    // @ts-expect-error private state setup
    tool.selectedTargets = [
      { kind: 'node', nodeId: { subpath_idx: 0, command_idx: 0 } },
      { kind: 'node', nodeId: { subpath_idx: 0, command_idx: 2 } },
    ];
    // @ts-expect-error private state setup
    tool.primaryTarget = { kind: 'node', nodeId: { subpath_idx: 0, command_idx: 2 } };
    const preventDefault = vi.fn();
    const stopImmediatePropagation = vi.fn();

    tool.onKeyDown({
      key: 'Delete',
      preventDefault,
      stopImmediatePropagation,
    } as unknown as KeyboardEvent, ctx);

    expect(preventDefault).toHaveBeenCalled();
    expect(stopImmediatePropagation).toHaveBeenCalled();
    expect(vectorService.deleteNodes).toHaveBeenCalledWith('path1', [
      { subpath_idx: 0, command_idx: 0 },
      { subpath_idx: 0, command_idx: 2 },
    ]);
    expect(vectorService.deleteNode).not.toHaveBeenCalled();
  });

  it('one Delete reaching the tool twice removes the nodes once', () => {
    const obj = primeThreeNodePathTool(tool);
    const ctx = makeToolContext({ selectedObjectIds: ['path1'], objects: [obj] });
    // @ts-expect-error private state setup
    tool.selectedTargets = [{ kind: 'node', nodeId: { subpath_idx: 0, command_idx: 1 } }];

    // The Edit menu command and the key press can both arrive for one press.
    tool.performNodeAction('delete', ctx);
    tool.onKeyDown({
      key: 'Backspace', preventDefault: vi.fn(), stopImmediatePropagation: vi.fn(),
    } as unknown as KeyboardEvent, ctx);

    expect(vectorService.deleteNodes).toHaveBeenCalledTimes(1);
  });

  it('one Delete reaching the tool twice removes a fully selected object once', () => {
    const obj = primeThreeNodePathTool(tool);
    const ctx = makeToolContext({ selectedObjectIds: ['path1'], objects: [obj] });
    // @ts-expect-error private state setup
    tool.selectedTargets = [0, 1, 2].map((command_idx) => ({
      kind: 'node', nodeId: { subpath_idx: 0, command_idx },
    }));
    const removeObject = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ removeObject } as never);

    tool.performNodeAction('delete', ctx);
    tool.onKeyDown({
      key: 'Backspace', preventDefault: vi.fn(), stopImmediatePropagation: vi.fn(),
    } as unknown as KeyboardEvent, ctx);

    expect(removeObject).toHaveBeenCalledTimes(1);
  });

  it('Delete removes the object when every editable node is selected', async () => {
    const obj = primeThreeNodePathTool(tool);
    const ctx = makeToolContext({
      selectedObjectIds: ['path1'],
      objects: [obj],
    });
    const removeObject = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ removeObject } as never);
    // @ts-expect-error private state setup
    tool.selectedTargets = [
      { kind: 'node', nodeId: { subpath_idx: 0, command_idx: 0 } },
      { kind: 'node', nodeId: { subpath_idx: 0, command_idx: 1 } },
      { kind: 'node', nodeId: { subpath_idx: 0, command_idx: 2 } },
    ];
    // @ts-expect-error private state setup
    tool.primaryTarget = { kind: 'node', nodeId: { subpath_idx: 0, command_idx: 2 } };
    const preventDefault = vi.fn();
    const stopImmediatePropagation = vi.fn();

    tool.onKeyDown({
      key: 'Delete',
      preventDefault,
      stopImmediatePropagation,
    } as unknown as KeyboardEvent, ctx);
    await Promise.resolve();

    expect(preventDefault).toHaveBeenCalled();
    expect(stopImmediatePropagation).toHaveBeenCalled();
    expect(removeObject).toHaveBeenCalledWith('path1');
    expect(vectorService.deleteNodes).not.toHaveBeenCalled();
    expect(tool.getOverlay()).toEqual({ type: 'none' });
    expect(ctx.requestRender).toHaveBeenCalled();
  });

  it('D removes the object when the hovered node is the only editable node', async () => {
    const obj = makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 0, y: 0 } });
    const ctx = makeToolContext({
      selectedObjectIds: ['path1'],
      objects: [obj],
    });
    const removeObject = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ removeObject } as never);
    // @ts-expect-error private state setup
    tool.objectId = 'path1';
    // @ts-expect-error private state setup
    tool.objectBounds = { min: { x: 0, y: 0 }, max: { x: 0, y: 0 } };
    // @ts-expect-error private state setup
    tool.pathBBox = { minX: 0, minY: 0, maxX: 0, maxY: 0, width: 0, height: 0 };
    // @ts-expect-error private state setup
    tool.editablePaths = [{
      closed: false,
      nodes: [{
        id: { subpath_idx: 0, command_idx: 0 },
        position: { x: 0, y: 0 },
        handle_in: null,
        handle_out: null,
        node_type: 'corner',
      }],
    }];
    // @ts-expect-error private state setup
    tool.hoveredEndpoint = { subpath_idx: 0, command_idx: 0 };

    tool.onKeyDown({ key: 'd' } as KeyboardEvent, ctx);
    await Promise.resolve();

    expect(removeObject).toHaveBeenCalledWith('path1');
    expect(vectorService.deleteNode).not.toHaveBeenCalled();
    expect(tool.getOverlay()).toEqual({ type: 'none' });
  });

  it('Delete in node edit mode does not fall through to object deletion when no nodes are selected', () => {
    const obj = primeThreeNodePathTool(tool);
    const ctx = makeToolContext({
      selectedObjectIds: ['path1'],
      objects: [obj],
    });
    const preventDefault = vi.fn();
    const stopImmediatePropagation = vi.fn();

    tool.onKeyDown({
      key: 'Delete',
      preventDefault,
      stopImmediatePropagation,
    } as unknown as KeyboardEvent, ctx);

    expect(preventDefault).toHaveBeenCalled();
    expect(stopImmediatePropagation).toHaveBeenCalled();
    expect(vectorService.deleteNodes).not.toHaveBeenCalled();
    expect(vectorService.deleteNode).not.toHaveBeenCalled();
  });

  it('arrow keys nudge selected nodes by 5 mm / 20 mm with Shift / 1 mm with Ctrl / 0.1 mm with Ctrl+Shift', () => {
    const obj = makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 10, y: 0 } });
    const ctx = makeToolContext({ selectedObjectIds: ['path1'], objects: [obj] });
    // @ts-expect-error private state setup
    tool.objectId = 'path1';
    // @ts-expect-error private state setup
    tool.objectBounds = { min: { x: 0, y: 0 }, max: { x: 10, y: 0 } };
    // @ts-expect-error private state setup
    tool.pathBBox = { minX: 0, minY: 0, maxX: 10, maxY: 0, width: 10, height: 0 };
    // @ts-expect-error private state setup
    tool.editablePaths = [{
      closed: false,
      nodes: [{
        id: { subpath_idx: 0, command_idx: 0 },
        position: { x: 0, y: 0 },
        handle_in: null,
        handle_out: null,
        node_type: 'corner',
      }],
    }];
    // @ts-expect-error private state setup
    tool.selectedTargets = [{ kind: 'node', nodeId: { subpath_idx: 0, command_idx: 0 } }];
    // @ts-expect-error private state setup
    tool.primaryTarget = { kind: 'node', nodeId: { subpath_idx: 0, command_idx: 0 } };

    vi.mocked(vectorService.updateNodesBatch).mockResolvedValue(obj);

    // Default: 5 mm step
    tool.onKeyDown(
      { key: 'ArrowRight', preventDefault: vi.fn() } as unknown as KeyboardEvent,
      ctx,
    );
    expect(vectorService.updateNodesBatch).toHaveBeenLastCalledWith('path1', [
      expect.objectContaining({ x: 5, y: 0 }),
    ]);

    // Reset position so the next nudge is from (0, 0)
    // @ts-expect-error private state reset
    tool.editablePaths[0].nodes[0].position = { x: 0, y: 0 };

    // Shift: 20 mm step
    tool.onKeyDown(
      { key: 'ArrowRight', shiftKey: true, preventDefault: vi.fn() } as unknown as KeyboardEvent,
      ctx,
    );
    expect(vectorService.updateNodesBatch).toHaveBeenLastCalledWith('path1', [
      expect.objectContaining({ x: 20, y: 0 }),
    ]);

    // @ts-expect-error private state reset
    tool.editablePaths[0].nodes[0].position = { x: 0, y: 0 };

    // Ctrl: 1 mm step
    tool.onKeyDown(
      { key: 'ArrowRight', ctrlKey: true, preventDefault: vi.fn() } as unknown as KeyboardEvent,
      ctx,
    );
    expect(vectorService.updateNodesBatch).toHaveBeenLastCalledWith('path1', [
      expect.objectContaining({ x: 1, y: 0 }),
    ]);

    // @ts-expect-error private state reset
    tool.editablePaths[0].nodes[0].position = { x: 0, y: 0 };

    // Ctrl+Shift: fine / 10 extra-fine step
    tool.onKeyDown(
      { key: 'ArrowRight', ctrlKey: true, shiftKey: true, preventDefault: vi.fn() } as unknown as KeyboardEvent,
      ctx,
    );
    expect(vectorService.updateNodesBatch).toHaveBeenLastCalledWith('path1', [
      expect.objectContaining({ x: 0.1, y: 0 }),
    ]);
  });

  it('drag-to-join commits the moved endpoint before joining subpaths', async () => {
    const obj = makeVectorPathObj('path1', { min: { x: 0, y: 0 }, max: { x: 20, y: 0 } });
    const ctx = makeToolContext({ selectedObjectIds: ['path1'], objects: [obj] });
    // @ts-expect-error private state setup
    tool.objectId = 'path1';
    // @ts-expect-error private state setup
    tool.objectBounds = { min: { x: 0, y: 0 }, max: { x: 20, y: 0 } };
    // @ts-expect-error private state setup
    tool.pathBBox = { minX: 0, minY: 0, maxX: 20, maxY: 0, width: 20, height: 0 };
    // @ts-expect-error private state setup
    tool.editablePaths = [{
      closed: false,
      nodes: [
        {
          id: { subpath_idx: 0, command_idx: 0 },
          position: { x: 0, y: 0 },
          handle_in: null,
          handle_out: null,
          node_type: 'corner',
        },
        {
          id: { subpath_idx: 0, command_idx: 1 },
          position: { x: 10.25, y: 0 },
          handle_in: null,
          handle_out: null,
          node_type: 'corner',
        },
      ],
    }, {
      closed: false,
      nodes: [
        {
          id: { subpath_idx: 1, command_idx: 0 },
          position: { x: 10, y: 0 },
          handle_in: null,
          handle_out: null,
          node_type: 'corner',
        },
        {
          id: { subpath_idx: 1, command_idx: 1 },
          position: { x: 20, y: 0 },
          handle_in: null,
          handle_out: null,
          node_type: 'corner',
        },
      ],
    }];
    const dragTarget: NodeSelectionTarget = {
      kind: 'node',
      nodeId: { subpath_idx: 0, command_idx: 1 },
    };
    // @ts-expect-error private state setup
    tool.selectedTargets = [dragTarget];
    // @ts-expect-error private state setup
    tool.primaryTarget = dragTarget;
    // @ts-expect-error private state setup
    tool.state = {
      type: 'dragging',
      target: dragTarget,
      startWorld: { x: 10, y: 0 },
      initialPoints: [{ target: dragTarget, world: { x: 10, y: 0 } }],
      excludedPoints: [],
      preferredTargetKey: null,
      handleReach: 1,
    };
    // @ts-expect-error private state setup
    tool.joinTargetNodeId = { subpath_idx: 1, command_idx: 0 };

    const pendingUpdate = deferred<ProjectObject>();
    vi.mocked(vectorService.updateNodesBatch).mockReturnValueOnce(pendingUpdate.promise);
    vi.mocked(vectorService.joinSubpaths).mockResolvedValue(obj);

    tool.onMouseUp(makeMouseEvent({ screenX: 1200, screenY: 200, worldX: 10, worldY: 0 }), ctx);

    expect(vectorService.updateNodesBatch).toHaveBeenCalledWith('path1', [
      {
        node_id: { subpath_idx: 0, command_idx: 1 },
        x: 10.25,
        y: 0,
        handle_type: null,
      },
    ]);
    expect(vectorService.joinSubpaths).not.toHaveBeenCalled();

    pendingUpdate.resolve(obj);

    await vi.waitFor(() => {
      expect(vectorService.joinSubpaths).toHaveBeenCalledWith(
        'path1',
        { subpath_idx: 0, command_idx: 1 },
        { subpath_idx: 1, command_idx: 0 },
      );
    });
  });
  it('drops node paths when the document changes between proxy validation and consumption', async () => {
    const object = makeVectorPathObj('path1', {min:{x:0,y:0},max:{x:10,y:10}});
    const ctx = makeToolContext({selectedObjectIds:['path1'],objects:[object]});
    const pending = deferred<EditablePath[]>();
    vi.mocked(vectorService.getEditablePath).mockReturnValueOnce(pending.promise);
    const preparation = tool.prepareForSelection(ctx);
    pending.resolve([makeLineEditablePath(0,{x:0,y:0},{x:10,y:10})]);
    queueMicrotask(beginNewDocument);
    await preparation;
    expect(uiState.setNodeEditNodeCount).not.toHaveBeenCalled();
    expect(ctx.setStatusMessage).not.toHaveBeenCalled();
  });

});
