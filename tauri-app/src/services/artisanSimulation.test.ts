import { expect, it } from 'vitest';
import { simulateArtisanLine } from './artisanSimulation';

it('limits individual segments and queue depth without changing endpoints', () => {
  for (const distance of [0.5, 10, 100, 133.7]) {
    const { segments, discarded } = simulateArtisanLine(distance, 20);
    expect(discarded).toBe(0);
    expect(segments[segments.length - 1]?.endMm).toBe(distance);
    segments.forEach(({ endMs, enqueueMs }, i) => {
      expect(endMs - (segments[i - 1]?.endMs ?? 0)).toBeLessThanOrEqual(500.000001);
      expect(endMs - enqueueMs).toBeLessThanOrEqual(600.000001);
    });
  }
});

it('drops unsent segments on cancel and retains the simulated backlog', () => {
  expect(simulateArtisanLine(100, 20, 0)).toMatchObject({ discarded: 10, remainingMs: 0 });
  expect(simulateArtisanLine(100, 20, 401)).toMatchObject({ discarded: 8, remainingMs: 599 });
  expect(() => simulateArtisanLine(NaN, 20)).toThrow();
  expect(() => simulateArtisanLine(100, 0)).toThrow();
  expect(() => simulateArtisanLine(1e9, 1)).toThrow();
});
