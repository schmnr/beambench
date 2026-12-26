import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { act, renderHook } from '@testing-library/react';
import { useMachineStore } from '../stores/machineStore';
import { useNotificationStore } from '../stores/notificationStore';
import { useMachinePolling } from './useMachinePolling';

// Mock machineService
vi.mock('../services/machineService', () => ({
  machineService: {
    listSerialPorts: vi.fn(),
    connect: vi.fn(),
    disconnect: vi.fn(),
    getMachineStatus: vi.fn(),
    getSessionState: vi.fn(),
    home: vi.fn(),
    unlock: vi.fn(),
    jog: vi.fn(),
    runPreflightCheck: vi.fn(),
    startJob: vi.fn(),
    getJobProgress: vi.fn(),
    pauseJob: vi.fn(),
    resumeJob: vi.fn(),
    cancelJob: vi.fn(),
    getMachineProfiles: vi.fn(),
    saveMachineProfile: vi.fn(),
    deleteMachineProfile: vi.fn(),
    setActiveProfile: vi.fn(),
  },
}));

describe('useMachinePolling', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    useMachineStore.setState({
      sessionState: 'disconnected',
      runtimeControllerModel: null,
      machineStatus: null,
      jobProgress: null,
      error: null,
    });
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  it('hydrates backend session while disconnected without starting connected polling', () => {
    const refreshStatus = vi.fn();
    const refreshSessionState = vi.fn();
    const refreshJobProgress = vi.fn();
    const hydrateSession = vi.fn().mockResolvedValue(undefined);
    useMachineStore.setState({
      refreshStatus,
      refreshSessionState,
      refreshJobProgress,
      hydrateSession,
    });

    renderHook(() => useMachinePolling());

    expect(hydrateSession).toHaveBeenCalledTimes(1);

    vi.advanceTimersByTime(1000);

    expect(refreshStatus).not.toHaveBeenCalled();
    expect(refreshSessionState).not.toHaveBeenCalled();
    expect(refreshJobProgress).not.toHaveBeenCalled();
    expect(hydrateSession).toHaveBeenCalledTimes(1);

    vi.advanceTimersByTime(1000);

    expect(hydrateSession).toHaveBeenCalledTimes(2);
  });

  it.each([true, false])(
    'keeps checking a laser that did not confirm a stop (known controller: %s)',
    (known) => {
      const refreshSessionState = vi.fn();
      const hydrateSession = vi.fn();
      useMachineStore.setState({
        sessionState: 'waiting_for_banner',
        runtimeControllerModel: known ? 'grbl' : null,
        refreshSessionState,
        hydrateSession,
      });

      renderHook(() => useMachinePolling());
      vi.advanceTimersByTime(1000);

      const [used, unused] = known
        ? [refreshSessionState, hydrateSession]
        : [hydrateSession, refreshSessionState];
      expect(used).toHaveBeenCalledTimes(3);
      expect(unused).not.toHaveBeenCalled();
    },
  );

  it('recovers a validating galvo laser through session polling and resumes the idle cadence', () => {
    const refreshStatus = vi.fn();
    const hydrateSession = vi.fn();
    const refreshSessionState = vi.fn()
      .mockResolvedValueOnce(undefined)
      .mockImplementationOnce(async () => { useMachineStore.setState({ sessionState: 'ready' }); })
      .mockResolvedValue(undefined);
    useMachineStore.setState({ sessionState: 'validating', runtimeControllerModel: 'bsl',
      refreshStatus, refreshSessionState, hydrateSession });
    const { unmount } = renderHook(() => useMachinePolling());
    expect(refreshSessionState).toHaveBeenCalledTimes(1);
    expect(refreshStatus).not.toHaveBeenCalled();
    act(() => vi.advanceTimersByTime(500));
    expect(useMachineStore.getState().sessionState).toBe('ready');
    expect(refreshStatus).toHaveBeenCalledTimes(1);
    act(() => vi.advanceTimersByTime(2000));
    expect(refreshStatus).toHaveBeenCalledTimes(2);
    expect(hydrateSession).not.toHaveBeenCalled();
    unmount();
  });

  it('keeps discovering a validating session whose controller is not identified yet', () => {
    const hydrateSession = vi.fn();
    useMachineStore.setState({ sessionState: 'validating', hydrateSession });
    const { unmount } = renderHook(() => useMachinePolling());
    act(() => vi.advanceTimersByTime(500));
    expect(hydrateSession).toHaveBeenCalledTimes(2);
    unmount();
  });

  it('refreshes status immediately and then polls when session is ready', () => {
    const refreshStatus = vi.fn().mockResolvedValue(undefined);
    const refreshSessionState = vi.fn().mockResolvedValue(undefined);
    useMachineStore.setState({
      sessionState: 'ready',
      refreshStatus,
      refreshSessionState,
    });

    renderHook(() => useMachinePolling());

    expect(refreshStatus).toHaveBeenCalledTimes(1);
    expect(refreshSessionState).toHaveBeenCalledTimes(1);

    vi.advanceTimersByTime(2000);

    expect(refreshStatus).toHaveBeenCalledTimes(2);
    expect(refreshSessionState).toHaveBeenCalledTimes(2);

    vi.advanceTimersByTime(2000);

    expect(refreshStatus).toHaveBeenCalledTimes(3);
    expect(refreshSessionState).toHaveBeenCalledTimes(3);
  });

  it('refreshes immediately and uses fast polling interval when session is active', () => {
    const refreshStatus = vi.fn().mockResolvedValue(undefined);
    const refreshSessionState = vi.fn().mockResolvedValue(undefined);
    useMachineStore.setState({
      sessionState: 'running',
      refreshStatus,
      refreshSessionState,
    });

    renderHook(() => useMachinePolling());

    expect(refreshStatus).toHaveBeenCalledTimes(1);
    expect(refreshSessionState).toHaveBeenCalledTimes(1);

    vi.advanceTimersByTime(500);

    expect(refreshStatus).toHaveBeenCalledTimes(2);
    expect(refreshSessionState).toHaveBeenCalledTimes(2);

    vi.advanceTimersByTime(500);

    expect(refreshStatus).toHaveBeenCalledTimes(3);
    expect(refreshSessionState).toHaveBeenCalledTimes(3);
  });

  it('starts job polling when job is running', () => {
    const refreshJobProgress = vi.fn().mockResolvedValue(undefined);
    useMachineStore.setState({
      sessionState: 'running',
      jobProgress: {
        state: 'running',
        total_lines: 100,
        queued_lines: 0,
        sent_lines: 50,
        acknowledged_lines: 45,
        elapsed_secs: 30,
        estimated_remaining_secs: 30,
        buffer_fill_bytes: 64,
      },
      refreshJobProgress,
    });

    renderHook(() => useMachinePolling());

    vi.advanceTimersByTime(250);

    expect(refreshJobProgress).toHaveBeenCalledTimes(1);

    vi.advanceTimersByTime(250);

    expect(refreshJobProgress).toHaveBeenCalledTimes(2);
  });

  function progressAt(state: string, depth_pass?: { pass: number; total: number }) {
    return {
      state,
      lines_sent: 0,
      lines_acknowledged: 0,
      lines_total: 0,
      progress_percent: 12,
      elapsed_secs: 0,
      estimated_remaining_secs: null,
      current_layer_id: null,
      error_message: null,
      buckets: [],
      ...(depth_pass ? { depth_pass } : {}),
    } as never;
  }

  it('keeps the pass of a stopped sliced job on screen after the progress bar clears', () => {
    useNotificationStore.setState({ notifications: [] });
    useMachineStore.setState({
      sessionState: 'running',
      jobProgress: progressAt('running', { pass: 37, total: 300 }),
      refreshStatus: vi.fn(),
      refreshSessionState: vi.fn(),
      refreshJobProgress: vi.fn(),
      hydrateSession: vi.fn().mockResolvedValue(undefined),
    });
    renderHook(() => useMachinePolling());
    expect(useNotificationStore.getState().notifications).toEqual([]);

    act(() => {
      useMachineStore.setState({ jobProgress: progressAt('cancelled', { pass: 37, total: 300 }) });
    });
    act(() => {
      vi.advanceTimersByTime(60_000);
    });

    expect(useMachineStore.getState().jobProgress).toBeNull();
    const messages = useNotificationStore.getState().notifications.map((n) => n.message);
    expect(messages).toEqual([
      'Last reported pass 37 of 300. Check the work before choosing Start at pass.',
    ]);
  });

  it('says nothing extra when a sliced job finishes or another job stops', () => {
    useNotificationStore.setState({ notifications: [] });
    useMachineStore.setState({
      sessionState: 'running',
      jobProgress: progressAt('running', { pass: 300, total: 300 }),
      refreshStatus: vi.fn(),
      refreshSessionState: vi.fn(),
      refreshJobProgress: vi.fn(),
      hydrateSession: vi.fn().mockResolvedValue(undefined),
    });
    renderHook(() => useMachinePolling());
    act(() => {
      useMachineStore.setState({ jobProgress: progressAt('completed', { pass: 300, total: 300 }) });
    });
    act(() => {
      vi.advanceTimersByTime(4_000);
    });
    act(() => {
      useMachineStore.setState({ jobProgress: progressAt('running') });
    });
    act(() => {
      useMachineStore.setState({ jobProgress: progressAt('failed') });
    });
    expect(useNotificationStore.getState().notifications).toEqual([]);
  });

  it('does not poll job when job state is idle', () => {
    const refreshJobProgress = vi.fn().mockResolvedValue(undefined);
    useMachineStore.setState({
      sessionState: 'ready',
      jobProgress: {
        state: 'completed',
        total_lines: 100,
        queued_lines: 0,
        sent_lines: 100,
        acknowledged_lines: 100,
        elapsed_secs: 60,
        estimated_remaining_secs: 0,
        buffer_fill_bytes: 0,
      },
      refreshJobProgress,
    });

    renderHook(() => useMachinePolling());

    vi.advanceTimersByTime(1000);

    expect(refreshJobProgress).not.toHaveBeenCalled();
  });

  it('cleans up intervals on unmount', () => {
    const refreshStatus = vi.fn().mockResolvedValue(undefined);
    const refreshSessionState = vi.fn().mockResolvedValue(undefined);
    useMachineStore.setState({
      sessionState: 'ready',
      refreshStatus,
      refreshSessionState,
    });

    const { unmount } = renderHook(() => useMachinePolling());

    expect(refreshStatus).toHaveBeenCalledTimes(1);

    vi.advanceTimersByTime(2000);
    expect(refreshStatus).toHaveBeenCalledTimes(2);

    unmount();

    vi.advanceTimersByTime(2000);
    // Should not have been called again after unmount
    expect(refreshStatus).toHaveBeenCalledTimes(2);
  });
});
