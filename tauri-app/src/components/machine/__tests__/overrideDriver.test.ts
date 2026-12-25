import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { OverrideAction } from '../../../types/machine';
import { createOverrideDriver, nextOverrideStep, STEP_GAP_MS } from '../overrideDriver';

const SIZE: Record<OverrideAction, number> = {
  reset: 0, increase_10: 10, decrease_10: -10, increase_1: 1, decrease_1: -1,
};

/** A controller that applies steps and reports them, unless told to miss some. */
function setup(start = 100) {
  const laser = { real: start, reported: start, sent: [] as OverrideAction[], seen: [] as number[], miss: 0 };
  const listeners = new Set<() => void>();
  const onTarget = vi.fn();
  const onError = vi.fn();
  const options = { fail: false, job: true };
  const driver = createOverrideDriver({
    send: async (action) => {
      if (options.fail) throw new Error('unplugged');
      laser.sent.push(action);
      if (laser.miss > 0) { laser.miss -= 1; return; }
      laser.real = action === 'reset' ? 100 : Math.min(200, Math.max(10, laser.real + SIZE[action]));
      laser.seen.push(laser.real);
    },
    read: () => laser.reported,
    onReading: (listener) => { listeners.add(listener); return () => listeners.delete(listener); },
    onTarget,
    onError,
    finishAfterClose: () => options.job,
  });
  const report = (times = 1, value = laser.real) => {
    for (let i = 0; i < times; i += 1) { laser.reported = value; for (const l of [...listeners]) l(); }
  };
  return { laser, driver, report, onTarget, onError, options, listeners };
}
const steps = (count: number) => vi.advanceTimersByTimeAsync(STEP_GAP_MS * count);

describe('override driver', () => {
  beforeEach(() => { vi.useFakeTimers(); });
  afterEach(() => { vi.useRealTimers(); });

  it('uses tens, then ones, and never passes the target', () => {
    for (let from = 10; from <= 200; from += 1) {
      for (const to of [10, 57, 99, 101, 109, 163, 200]) {
        let at = from;
        for (let i = 0; at !== to; i += 1) {
          expect(i).toBeLessThan(30);
          at += SIZE[nextOverrideStep(at, to)!];
          expect(from < to ? at <= to : at >= to).toBe(true);
        }
      }
      expect(nextOverrideStep(from, 100)).toBe(from === 100 ? null : 'reset');
    }
  });

  it('sends one step at a time and holds the target until the laser reports it', async () => {
    const { laser, driver, report, onTarget, listeners } = setup();
    driver.moveTo(87);
    await steps(0);
    expect(laser.sent).toEqual(['decrease_10']);
    await steps(10);
    expect(laser.sent).toEqual(['decrease_10', 'decrease_1', 'decrease_1', 'decrease_1']);
    expect(onTarget).toHaveBeenLastCalledWith(87);
    report(3);
    await steps(1);
    expect(onTarget).toHaveBeenLastCalledWith(null);
    expect(laser.real).toBe(87);
    expect(listeners.size).toBe(0);
  });

  it('makes up a step the controller missed', async () => {
    const { laser, driver, report, onTarget } = setup();
    laser.miss = 1;
    driver.moveTo(130);
    await steps(10);
    expect(laser.real).toBe(120);
    report(3);
    await steps(10);
    expect(laser.real).toBe(130);
    report(3);
    await steps(1);
    expect(onTarget).toHaveBeenLastCalledWith(null);
  });

  it('does not repeat steps when the report has not changed', async () => {
    const { laser, driver, report, onTarget } = setup();
    driver.moveTo(120);
    await steps(10);
    report(3, 100);
    await steps(20);
    expect(laser.sent).toHaveLength(2);
    expect(onTarget).toHaveBeenLastCalledWith(null);
  });

  it('follows the newest target, both between steps and while waiting for the report', async () => {
    const { laser, driver, report } = setup();
    driver.moveTo(180);
    await steps(2);
    driver.moveTo(90);
    await steps(20);
    expect(laser.real).toBe(90);
    expect(Math.max(...laser.seen)).toBeLessThan(150);
    driver.moveTo(95);
    await steps(10);
    expect(laser.real).toBe(95);
    report(3);
  });

  it('keeps waiting when asked for the same value again', async () => {
    const { driver, onTarget } = setup();
    driver.moveTo(110);
    await steps(5);
    driver.moveTo(110);
    await steps(5);
    expect(onTarget).toHaveBeenCalledExactlyOnceWith(110);
  });

  it('finishes a change after the panel closes, but only while the job runs', async () => {
    const running = setup();
    running.driver.moveTo(50);
    await steps(1);
    running.driver.close();
    await steps(20);
    expect(running.laser.real).toBe(50);
    expect(running.onTarget).toHaveBeenCalledTimes(1);

    const ended = setup();
    ended.driver.moveTo(50);
    await steps(1);
    const before = ended.laser.sent.length;
    ended.options.job = false;
    ended.driver.close();
    await steps(20);
    expect(ended.laser.sent).toHaveLength(before);
  });

  it('reports a failed send once and lets go of the target', async () => {
    const { driver, onTarget, onError, options } = setup();
    options.fail = true;
    driver.moveTo(50);
    await steps(5);
    expect(onError).toHaveBeenCalledTimes(1);
    expect(onTarget).toHaveBeenLastCalledWith(null);
  });
});
