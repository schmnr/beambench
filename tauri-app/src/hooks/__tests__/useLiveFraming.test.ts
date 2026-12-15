import { act, cleanup, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { LIVE_FRAME_RETRY_MS, LIVE_FRAME_SETTLE_MS, useLiveFraming } from '../useLiveFraming';
import { machineService } from '../../services/machineService';
import { useMachineStore } from '../../stores/machineStore';
import { useProjectStore } from '../../stores/projectStore';
import { useUiStore } from '../../stores/uiStore';
import type { Project } from '../../types/project';
import type { JobProgress } from '../../types/machine';

vi.mock('../../services/machineService', () => ({
  machineService: { updateBslFrame: vi.fn(), updateFrame: vi.fn(), finishFraming: vi.fn(), emergencyStop: vi.fn() },
}));

const project = (id: string) => ({ metadata: { project_id: id } }) as Project;
const settle = () => act(async () => { await vi.advanceTimersByTimeAsync(LIVE_FRAME_SETTLE_MS); });

function frameWithBsl(open: Project) {
  useProjectStore.setState({ project: open });
  useMachineStore.setState({
    frameMode: 'rectangular',
    bslFrame: { id: 'frame', projectId: open.metadata.project_id },
    framed: { frameId: 'frame', projectId: open.metadata.project_id, project: open, mode: 'rectangular', selection: null, speed: 0 },
  });
}

function frameWithJcz(open: Project) {
  useProjectStore.setState({ project: open });
  useUiStore.setState({ moveWindowJogFeedRateMmMin: 3000 });
  useMachineStore.setState({
    frameMode: 'rectangular',
    controllerSelection: { mode: 'known_driver', driver: 'jcz_galvo' },
    jobProgress: { continuous_frame: { id: 'lap', finishing: false } } as JobProgress,
    framed: { frameId: 'lap', projectId: open.metadata.project_id, project: open, mode: 'rectangular', selection: null, speed: 3000 },
  });
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.mocked(machineService.updateBslFrame).mockResolvedValue(true);
  vi.mocked(machineService.updateFrame).mockResolvedValue(true);
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.resetAllMocks();
  useProjectStore.setState({ project: null, selectedObjectIds: [] });
  useMachineStore.setState({
    bslFrame: null, framed: null, frameNotice: null, jobProgress: null, frameMode: 'rectangular',
    frameSelectedOnly: false, runtimeControllerModel: null, loading: false,
    controllerSelection: { mode: 'auto_detect' },
  });
});

it('sends nothing while the artwork and the shape stay as they were framed', async () => {
  frameWithBsl(project('paper'));
  renderHook(() => useLiveFraming());
  await settle();
  expect(machineService.updateBslFrame).not.toHaveBeenCalled();
});

it('has a BSL frame follow the artwork once the edits settle', async () => {
  frameWithBsl(project('paper'));
  renderHook(() => useLiveFraming());
  act(() => useProjectStore.setState({ project: project('paper') }));
  act(() => useProjectStore.setState({ project: project('paper') }));
  expect(machineService.updateBslFrame).not.toHaveBeenCalled();
  await settle();
  expect(machineService.updateBslFrame).toHaveBeenCalledExactlyOnceWith('frame', 'paper', 'rectangular', undefined);
});

it('has the frame follow another shape', async () => {
  frameWithBsl(project('paper'));
  renderHook(() => useLiveFraming());
  act(() => useMachineStore.getState().setFrameMode('contour'));
  await settle();
  expect(machineService.updateBslFrame).toHaveBeenCalledExactlyOnceWith('frame', 'paper', 'contour', undefined);
});

it('says why the frame could not follow, and clears it when it can again', async () => {
  frameWithBsl(project('paper'));
  renderHook(() => useLiveFraming());
  vi.mocked(machineService.updateBslFrame).mockRejectedValueOnce(new Error('A mirror destination is outside the project field.'));
  act(() => useProjectStore.setState({ project: project('paper') }));
  await settle();
  expect(useMachineStore.getState().frameNotice).toContain('outside');
  act(() => useProjectStore.setState({ project: project('paper') }));
  await settle();
  expect(useMachineStore.getState().frameNotice).toBeNull();
});

it('drops an answer that a newer change has overtaken', async () => {
  frameWithBsl(project('paper'));
  renderHook(() => useLiveFraming());
  let refuse!: (error: Error) => void;
  vi.mocked(machineService.updateBslFrame).mockImplementationOnce(() => new Promise((_, reject) => { refuse = reject; }));
  act(() => useProjectStore.setState({ project: project('paper') }));
  await settle();
  act(() => useProjectStore.setState({ project: project('paper') }));
  await settle();
  await act(async () => { refuse(new Error('too late')); });
  expect(useMachineStore.getState().frameNotice).toBeNull();
});

it('has a continuous JCZ frame follow the artwork, shape and speed', async () => {
  frameWithJcz(project('paper'));
  renderHook(() => useLiveFraming());
  act(() => useProjectStore.setState({ project: project('paper') }));
  await settle();
  expect(machineService.updateFrame).toHaveBeenCalledExactlyOnceWith('lap', 'paper', 'rectangular', undefined, 3000);
});

it('leaves alone a frame it did not start, and one that is finishing', async () => {
  frameWithJcz(project('paper'));
  useMachineStore.setState({ jobProgress: { continuous_frame: { id: 'material-test', finishing: false } } as JobProgress });
  const hook = renderHook(() => useLiveFraming());
  act(() => useProjectStore.setState({ project: project('paper') }));
  await settle();
  hook.unmount();
  frameWithJcz(project('paper'));
  useMachineStore.setState({ jobProgress: { continuous_frame: { id: 'lap', finishing: true } } as JobProgress });
  renderHook(() => useLiveFraming());
  act(() => useProjectStore.setState({ project: project('paper') }));
  await settle();
  expect(machineService.updateFrame).not.toHaveBeenCalled();
});

it('stops the frame when another project is opened', async () => {
  frameWithJcz(project('paper'));
  renderHook(() => useLiveFraming());
  act(() => useProjectStore.setState({ project: project('card') }));
  await settle();
  expect(machineService.finishFraming).toHaveBeenCalledExactlyOnceWith('lap');
  expect(machineService.updateFrame).not.toHaveBeenCalled();
});

it('follows the selection only while Selection only is on', async () => {
  frameWithBsl(project('paper'));
  renderHook(() => useLiveFraming());
  // A frame of the whole job is not disturbed by a click on the canvas.
  act(() => useProjectStore.setState({ selectedObjectIds: ['a'] }));
  await settle();
  expect(machineService.updateBslFrame).not.toHaveBeenCalled();
  act(() => useMachineStore.getState().setFrameSelectedOnly(true));
  await settle();
  expect(machineService.updateBslFrame).toHaveBeenLastCalledWith('frame', 'paper', 'rectangular', ['a']);
  // Nothing selected is sent as it is, for the laser to refuse.
  act(() => useProjectStore.setState({ selectedObjectIds: [] }));
  await settle();
  expect(machineService.updateBslFrame).toHaveBeenLastCalledWith('frame', 'paper', 'rectangular', []);
  act(() => useMachineStore.getState().setFrameSelectedOnly(false));
  await settle();
  expect(machineService.updateBslFrame).toHaveBeenLastCalledWith('frame', 'paper', 'rectangular', undefined);
});

it('asks again a frame the laser had not taken up yet, without a notice', async () => {
  frameWithBsl(project('paper'));
  renderHook(() => useLiveFraming());
  vi.mocked(machineService.updateBslFrame)
    .mockRejectedValueOnce(new Error('[frame_not_running] Framing has stopped.'));
  act(() => useProjectStore.setState({ project: project('paper') }));
  await settle();
  expect(useMachineStore.getState().frameNotice).toBeNull();
  await act(async () => { await vi.advanceTimersByTimeAsync(LIVE_FRAME_RETRY_MS + LIVE_FRAME_SETTLE_MS); });
  expect(machineService.updateBslFrame).toHaveBeenCalledTimes(2);
  expect(useMachineStore.getState().frameNotice).toBeNull();
});

it('asks a frame to stop once when another project is opened, whatever changes next', async () => {
  frameWithBsl(project('paper'));
  const stop = vi.fn(async () => {});
  useMachineStore.setState({ emergencyStop: stop });
  renderHook(() => useLiveFraming());
  act(() => useProjectStore.setState({ project: project('card') }));
  act(() => useMachineStore.getState().setFrameMode('contour'));
  act(() => useProjectStore.setState({ project: project('card') }));
  await settle();
  expect(stop).toHaveBeenCalledTimes(1);
  expect(machineService.updateBslFrame).not.toHaveBeenCalled();
});

it('follows a JCZ frame on a connection the app took up again', async () => {
  frameWithJcz(project('paper'));
  useMachineStore.setState({ controllerSelection: { mode: 'auto_detect' }, runtimeControllerModel: 'jcz_lmc' });
  renderHook(() => useLiveFraming());
  act(() => useProjectStore.setState({ project: project('paper') }));
  await settle();
  expect(machineService.updateFrame).toHaveBeenCalledTimes(1);
});

it('forgets what a frame was asked to trace once it has ended', async () => {
  frameWithJcz(project('paper'));
  renderHook(() => useLiveFraming());
  act(() => useMachineStore.setState({ jobProgress: null, frameNotice: 'Outside the field' }));
  expect(useMachineStore.getState().framed).toBeNull();
  expect(useMachineStore.getState().frameNotice).toBeNull();
});
