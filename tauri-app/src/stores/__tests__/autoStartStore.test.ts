import { afterEach, describe, expect, it, vi } from 'vitest';
import { useAutoStartStore } from '../autoStartStore';
import { useNotificationStore } from '../notificationStore';

const initial = useAutoStartStore.getState();
const initialNotifications = useNotificationStore.getState();

afterEach(() => {
  vi.useRealTimers();
  useAutoStartStore.setState(initial, true);
  useNotificationStore.setState(initialNotifications, true);
});

describe('starting the next part by itself', () => {
  it('is off until the user switches it on', () => {
    expect(useAutoStartStore.getState().enabled).toBe(false);
    useAutoStartStore.getState().partCompleted({ number: 1, wanted: 5 });
    expect(useAutoStartStore.getState().countdown).toBeNull();
  });

  it('counts down to the next part after a completed part while parts remain', () => {
    vi.useFakeTimers();
    vi.setSystemTime(1_000_000);
    useAutoStartStore.getState().setEnabled(true);
    useAutoStartStore.getState().setDelaySecs(8);
    useAutoStartStore.getState().partCompleted({ number: 3, wanted: 5 });
    expect(useAutoStartStore.getState().countdown).toEqual({ endsAt: 1_008_000, number: 4, wanted: 5 });
  });

  it('ends at the target and never runs without one', () => {
    useAutoStartStore.getState().setEnabled(true);
    useAutoStartStore.getState().partCompleted({ number: 5, wanted: 5 });
    expect(useAutoStartStore.getState()).toMatchObject({ enabled: false, countdown: null });

    useAutoStartStore.getState().setEnabled(true);
    useAutoStartStore.getState().partCompleted({ number: 2, wanted: 0 });
    expect(useAutoStartStore.getState()).toMatchObject({ enabled: false, countdown: null });
  });

  it('keeps the wait between 1 and 600 seconds', () => {
    const { setDelaySecs } = useAutoStartStore.getState();
    setDelaySecs(0);
    expect(useAutoStartStore.getState().delaySecs).toBe(1);
    setDelaySecs(10_000);
    expect(useAutoStartStore.getState().delaySecs).toBe(600);
    setDelaySecs(Number.NaN);
    expect(useAutoStartStore.getState().delaySecs).toBe(600);
  });

  it('stop switches it off, ends the countdown and can tell the user', () => {
    useAutoStartStore.getState().setEnabled(true);
    useAutoStartStore.getState().partCompleted({ number: 1, wanted: 5 });
    useAutoStartStore.getState().stop(true);
    expect(useAutoStartStore.getState()).toMatchObject({ enabled: false, countdown: null });
    const notices = useNotificationStore.getState().notifications;
    expect(notices).toHaveLength(1);
    expect(notices[0].message).toBe('Auto-start is off. Press "Start" for the next part.');

    // Already off: nothing more to say.
    useAutoStartStore.getState().stop(true);
    expect(useNotificationStore.getState().notifications).toHaveLength(1);
  });

  it('switching it on or off by hand drops a running countdown', () => {
    useAutoStartStore.getState().setEnabled(true);
    useAutoStartStore.getState().partCompleted({ number: 1, wanted: 5 });
    useAutoStartStore.getState().setEnabled(false);
    expect(useAutoStartStore.getState().countdown).toBeNull();
  });
});
