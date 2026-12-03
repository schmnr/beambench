import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  getSelectionBounds,
  moveLaserToSelection,
  moveSelectedToPageAnchor,
  nestSelected,
} from './arrangeActions';
import { machineService } from '../services/machineService';
import { projectService } from '../services/projectService';
import { makeProject, makeProjectObject } from '../test-utils/projectFixtures';
import { useNotificationStore } from '../stores/notificationStore';
import { useProjectStore } from '../stores/projectStore';
import { useUiStore } from '../stores/uiStore';

vi.mock('../services/projectService', () => ({
  projectService: {
    nestSelected: vi.fn(),
  },
}));
vi.mock('../services/machineService', () => ({
  machineService: {
    moveLaserToProjectPoint: vi.fn(),
  },
}));

const initialProjectState = useProjectStore.getState();
const initialNotificationState = useNotificationStore.getState();
const initialUiState = useUiStore.getState();

afterEach(() => {
  vi.mocked(projectService.nestSelected).mockReset();
  useProjectStore.setState(initialProjectState, true);
  useNotificationStore.setState(initialNotificationState, true);
  useUiStore.setState(initialUiState, true);
});

describe('arrangeActions Nest Selected', () => {
  it('runs in-app nesting, refetches the project, and selects placed roots', async () => {
    vi.mocked(projectService.nestSelected).mockResolvedValue({
      targetContainerId: 'container',
      placedObjectIds: ['a', 'b'],
      unplacedObjectIds: [],
      utilization: 0.4,
      elapsedMs: 12,
    });
    const loadProject = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ selectedObjectIds: ['container', 'a', 'b'], loadProject });

    await nestSelected();

    expect(projectService.nestSelected).toHaveBeenCalledWith(
      ['container', 'a', 'b'],
      useUiStore.getState().nestSettings,
    );
    expect(loadProject).toHaveBeenCalledWith({ invalidatePreview: true });
    expect(useProjectStore.getState().selectedObjectIds).toEqual(['a', 'b']);
    const notifications = useNotificationStore.getState().notifications;
    expect(notifications[notifications.length - 1]).toMatchObject({
      message: 'Nested 2 objects.',
      type: 'success',
    });
    expect(useUiStore.getState().nestingInProgress).toBe(false);
  });

  it('uses dialog-provided object ids and settings when supplied', async () => {
    vi.mocked(projectService.nestSelected).mockResolvedValue({
      targetContainerId: 'container',
      placedObjectIds: ['part'],
      unplacedObjectIds: [],
      utilization: 0.5,
      elapsedMs: 15,
    });
    const loadProject = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ selectedObjectIds: ['other'], loadProject });
    const settings = {
      ...useUiStore.getState().nestSettings,
      paddingMm: 2.5,
      allowMirror: true,
    };

    await nestSelected(settings, ['container', 'part']);

    expect(projectService.nestSelected).toHaveBeenCalledWith(['container', 'part'], settings);
    expect(loadProject).toHaveBeenCalledWith({ invalidatePreview: true });
    expect(useProjectStore.getState().selectedObjectIds).toEqual(['part']);
  });

  it('treats partial native results as contract failures without refetching', async () => {
    vi.mocked(projectService.nestSelected).mockResolvedValue({
      targetContainerId: 'container',
      placedObjectIds: ['a'],
      unplacedObjectIds: ['b'],
      utilization: 0.2,
      elapsedMs: 20,
    });
    const loadProject = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ selectedObjectIds: ['container', 'a', 'b'], loadProject });

    await nestSelected();

    expect(loadProject).not.toHaveBeenCalled();
    expect(useProjectStore.getState().selectedObjectIds).toEqual(['container', 'a', 'b']);
    const notifications = useNotificationStore.getState().notifications;
    expect(notifications[notifications.length - 1]).toMatchObject({
      message: 'Nesting could not fit 1 object(s) inside the selected container',
      type: 'error',
    });
  });

  it('shows backend validation errors without refetching or leaking external workflow details', async () => {
    vi.mocked(projectService.nestSelected).mockRejectedValue({
      code: 'no_container',
      message: 'Select a closed vector-compatible container for nesting',
    });
    const loadProject = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ selectedObjectIds: ['a', 'b'], loadProject });

    await nestSelected();

    expect(loadProject).not.toHaveBeenCalled();
    const notifications = useNotificationStore.getState().notifications;
    expect(notifications[notifications.length - 1]).toMatchObject({
      message: 'Select a closed vector-compatible container for nesting',
      type: 'error',
    });
    expect(useUiStore.getState().nestingInProgress).toBe(false);
  });

  it('formats structured unplaced errors with object names', async () => {
    vi.mocked(projectService.nestSelected).mockRejectedValue({
      code: 'unplaced',
      message: 'Nesting could not fit 1 object(s) inside the selected container',
      unplacedObjectIds: ['b'],
    });
    const loadProject = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({
      selectedObjectIds: ['container', 'a', 'b'],
      loadProject,
      project: {
        objects: [{ id: 'b', name: 'Large star' }],
      } as never,
    });

    await nestSelected();

    expect(loadProject).not.toHaveBeenCalled();
    const notifications = useNotificationStore.getState().notifications;
    expect(notifications[notifications.length - 1]).toMatchObject({
      message: 'Nesting could not fit 1 object(s) inside the selected container\nAffected: Large star',
      type: 'error',
    });
  });

  it('handles an invalid native return shape without crashing selection state', async () => {
    vi.mocked(projectService.nestSelected).mockResolvedValue('/tmp/old-native-result.svg' as never);
    const loadProject = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({ selectedObjectIds: ['a', 'b'], loadProject });

    await nestSelected();

    expect(loadProject).not.toHaveBeenCalled();
    expect(useProjectStore.getState().selectedObjectIds).toEqual(['a', 'b']);
    const notifications = useNotificationStore.getState().notifications;
    expect(notifications[notifications.length - 1]).toMatchObject({
      message: 'Nest Selected returned an invalid result.',
      type: 'error',
    });
    expect(useUiStore.getState().nestingInProgress).toBe(false);
  });

  it('notifies instead of silently no-oping when nothing is selected', async () => {
    useProjectStore.setState({ selectedObjectIds: [] });

    await nestSelected();

    expect(projectService.nestSelected).not.toHaveBeenCalled();
    const notifications = useNotificationStore.getState().notifications;
    expect(notifications[notifications.length - 1]).toMatchObject({
      message: 'Select objects before nesting.',
      type: 'info',
    });
  });

  it('does not queue another nest while one is already pending', async () => {
    useProjectStore.setState({ selectedObjectIds: ['container', 'part'] });
    useUiStore.getState().setNestingInProgress(true);

    await nestSelected();

    expect(projectService.nestSelected).not.toHaveBeenCalled();
    expect(useUiStore.getState().nestingInProgress).toBe(true);
    expect(useNotificationStore.getState().notifications).toEqual([]);
  });
});

describe('selection bounds of rotated and scaled artwork', () => {
  // A 100 x 10 bar turned a quarter turn about its centre: it is drawn
  // 10 wide and 100 tall, from (45, -45) to (55, 55).
  const turnedBar = makeProjectObject({
    id: 'bar',
    bounds: { min: { x: 0, y: 0 }, max: { x: 100, y: 10 } },
    transform: { a: 0, b: 1, c: -1, d: 0, tx: 0, ty: 0 },
  });
  // A 10 x 10 square drawn at twice its size about its centre.
  const doubledSquare = makeProjectObject({
    id: 'square',
    bounds: { min: { x: 0, y: 0 }, max: { x: 10, y: 10 } },
    transform: { a: 2, b: 0, c: 0, d: 2, tx: 0, ty: 0 },
  });

  it('measures a rotated object where it is drawn', () => {
    expect(getSelectionBounds({ objects: [turnedBar] }, ['bar'])).toEqual({
      minX: 45,
      minY: -45,
      maxX: 55,
      maxY: 55,
      w: 10,
      h: 100,
    });
  });

  it('measures a scaled object where it is drawn', () => {
    expect(getSelectionBounds({ objects: [doubledSquare] }, ['square'])).toEqual({
      minX: -5,
      minY: -5,
      maxX: 15,
      maxY: 15,
      w: 20,
      h: 20,
    });
  });

  it('leaves an object without a transform as it is', () => {
    const plain = makeProjectObject({ id: 'plain' });
    expect(getSelectionBounds({ objects: [plain] }, ['plain'])).toEqual({
      minX: 0,
      minY: 0,
      maxX: 10,
      maxY: 10,
      w: 10,
      h: 10,
    });
  });

  it('sends the laser to the visible corner of a rotated object', async () => {
    useProjectStore.setState({
      project: makeProject({ objects: [turnedBar] }),
      selectedObjectIds: ['bar'],
    });

    await moveLaserToSelection('upper_left');

    expect(machineService.moveLaserToProjectPoint).toHaveBeenCalledWith(
      45,
      -45,
      useUiStore.getState().moveWindowJogFeedRateMmMin,
    );
  });

  it('moves a rotated object by its visible corner to the page corner', async () => {
    const moveObjectsTo = vi.fn().mockResolvedValue(undefined);
    useProjectStore.setState({
      project: makeProject({ objects: [turnedBar] }),
      selectedObjectIds: ['bar'],
      moveObjectsTo,
    });

    await moveSelectedToPageAnchor('upper_left');

    // The target is where the visible top-left corner should end up.
    expect(moveObjectsTo).toHaveBeenCalledWith(['bar'], 0, 0);
  });
});
