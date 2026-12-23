import { act, cleanup, renderHook } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { useCalibrationFrame } from '../useCalibrationFrame';
import { machineService } from '../../services/machineService';
import { useMachineStore } from '../../stores/machineStore';
import { makeJobProgress } from '../../test-utils/projectFixtures';
import type { JobProgress } from '../../types/machine';

const initial = useMachineStore.getState();
const frame = makeJobProgress({ state: 'running', continuous_frame: { id: 'square', finishing: false } });

afterEach(() => {
  cleanup();
  useMachineStore.setState(initial, true);
  vi.restoreAllMocks();
});

it('keeps ownership of the pending frame through overlapping start and stop requests', async () => {
  const cancel = vi.spyOn(machineService, 'cancelJob').mockResolvedValue(undefined);
  const { result } = renderHook(() => useCalibrationFrame());
  const duplicate = vi.fn();
  let resolve!: (value: JobProgress) => void;
  await act(async () => {
    const pending = result.current.start(() => new Promise((accept) => { resolve = accept; }));
    await result.current.start(duplicate);
    const stopping = result.current.stop();
    await result.current.start(duplicate);
    resolve(frame);
    await Promise.all([pending, stopping, result.current.stop()]);
  });
  expect(duplicate).not.toHaveBeenCalled();
  expect(cancel).toHaveBeenCalledExactlyOnceWith('square');
  expect(result.current.framing).toBe(false);
});

it('targets the last active lap if both the update and cancellation fail', async () => {
  vi.spyOn(machineService, 'cancelJob').mockRejectedValue(new Error('busy'));
  const finishFraming = vi.fn().mockResolvedValue(undefined);
  const emergencyStop = vi.fn();
  useMachineStore.setState({ finishFraming, emergencyStop });
  const { result } = renderHook(() => useCalibrationFrame());
  await act(async () => {
    await result.current.start(async () => frame);
    await expect(result.current.start(async () => { throw new Error('invalid'); })).rejects.toThrow('invalid');
    await result.current.stop();
  });
  expect(finishFraming).toHaveBeenCalledExactlyOnceWith('square');
  expect(emergencyStop).not.toHaveBeenCalled();
});

it.each(['emergency stop', 'terminal job event', 'disconnect'])(
  'releases the frame after %s and accepts a fresh start', async (event) => {
    useMachineStore.setState({ sessionState: 'ready' });
    const cancel = vi.spyOn(machineService, 'cancelJob').mockResolvedValue(undefined);
    const { result } = renderHook(() => useCalibrationFrame());
    const start = vi.fn().mockResolvedValue(frame);
    await act(async () => { await result.current.start(start); });
    expect(result.current.framing).toBe(true);
    act(() => {
      if (event === 'emergency stop') {
        useMachineStore.setState((s) => ({ emergencyStopGeneration: s.emergencyStopGeneration + 1 }));
      } else if (event === 'terminal job event') {
        useMachineStore.setState((s) => ({ jobLifecycleGeneration: s.jobLifecycleGeneration + 1 }));
      } else {
        useMachineStore.setState({ sessionState: 'disconnected' });
        useMachineStore.setState({ sessionState: 'ready' });
      }
    });
    expect(result.current.framing).toBe(false);
    expect(result.current.frame.current).toBeNull();
    expect(cancel).not.toHaveBeenCalled();
    await act(async () => { await result.current.start(start); });
    expect(start).toHaveBeenCalledTimes(2);
    expect(result.current.framing).toBe(true);
    await act(async () => { await result.current.stop(); });
  },
);

it('cancels a late JCZ start by ID without invalidating the replacement frame', async () => {
  const cancel = vi.spyOn(machineService, 'cancelJob').mockResolvedValue(undefined);
  const { result } = renderHook(() => useCalibrationFrame());
  let resolve!: (value: JobProgress) => void;
  let pending!: Promise<void>;
  act(() => {
    pending = result.current.start(() => new Promise((accept) => { resolve = accept; }));
    useMachineStore.setState((s) => ({ emergencyStopGeneration: s.emergencyStopGeneration + 1 }));
  });
  expect(result.current.frame.current).toBeNull();
  await act(async () => {
    await result.current.start(async () => makeJobProgress({
      state: 'running', continuous_frame: { id: 'replacement', finishing: false },
    }));
    resolve(frame);
    await pending;
  });
  expect(cancel).toHaveBeenCalledExactlyOnceWith('square');
  expect(result.current.framing).toBe(true);
  await act(async () => { await result.current.stop(); });
  expect(cancel).toHaveBeenLastCalledWith('replacement');
});
