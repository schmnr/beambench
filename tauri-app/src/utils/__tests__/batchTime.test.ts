import { describe, expect, it } from 'vitest';
import { batchTime, formatClock } from '../batchTime';

const run = (parts_done: number, parts_wanted: number, laser_ms?: number) => ({ parts_done, parts_wanted, laser_ms });
const job = (elapsed_secs: number, estimated_remaining_secs: number, state = 'running') => ({
  state, elapsed_secs, estimated_remaining_secs, part: { number: 1, wanted: 0 },
}) as Parameters<typeof batchTime>[1];

describe('formatClock', () => {
  it('reads like a clock', () => {
    expect(formatClock(0)).toBe('0:00');
    expect(formatClock(Number.NaN)).toBe('0:00');
    expect(formatClock(42)).toBe('0:42');
    expect(formatClock(725)).toBe('12:05');
    expect(formatClock(3800)).toBe('1:03:20');
  });
});

describe('batchTime', () => {
  it('has nothing to show before the first part', () => {
    expect(batchTime(run(0, 20), null)).toBeNull();
    expect(batchTime(run(0, 20, 0), null)).toBeNull();
  });

  it('uses the average of the finished parts for the parts left', () => {
    expect(batchTime(run(4, 20, 240_000), null)).toEqual({ elapsedSecs: 240, remainingSecs: 960 });
  });

  it('shows only the time so far without a target or past it', () => {
    expect(batchTime(run(4, 0, 240_000), null)).toEqual({ elapsedSecs: 240, remainingSecs: null });
    expect(batchTime(run(20, 20, 1_200_000), null)).toEqual({ elapsedSecs: 1200, remainingSecs: null });
    expect(batchTime(run(21, 20, 1_260_000), null)).toEqual({ elapsedSecs: 1260, remainingSecs: null });
  });

  it('counts the running part', () => {
    expect(batchTime(run(4, 20, 240_000), job(15, 45))).toEqual({ elapsedSecs: 255, remainingSecs: 945 });
  });

  it('uses the first job’s own estimate until a part is done', () => {
    expect(batchTime(run(0, 3), job(10, 50))).toEqual({ elapsedSecs: 10, remainingSecs: 170 });
  });

  it('ignores a job that is not a counted part or has ended', () => {
    expect(batchTime(run(1, 3, 60_000), { ...job(10, 50)!, part: undefined })).toEqual({ elapsedSecs: 60, remainingSecs: 120 });
    expect(batchTime(run(1, 3, 60_000), job(10, 50, 'completed'))).toEqual({ elapsedSecs: 60, remainingSecs: 120 });
  });

  it('adds the wait before each part that still has to start', () => {
    expect(batchTime(run(1, 3, 60_000), null, 5)).toEqual({ elapsedSecs: 60, remainingSecs: 130 });
    expect(batchTime(run(1, 3, 60_000), job(20, 40), 5)).toEqual({ elapsedSecs: 80, remainingSecs: 105 });
  });
});
