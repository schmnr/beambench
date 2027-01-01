// Local planning model only. No acceleration, firmware, or transport timing.
export type ArtisanMove = {
  distanceMm: number;
  speedMmS: number;
  powerPercent: number;
};

export function simulateArtisanJob(moves: readonly ArtisanMove[], cancelAtMs = Infinity) {
  if (!moves.length || moves.length > 10000 || !(cancelAtMs >= 0)) {
    throw new RangeError('Invalid simulated job');
  }
  const segments = [];
  let peakMs = 0;
  let count = 0;
  let elapsed = 0;
  let distance = 0;
  for (const { distanceMm, speedMmS, powerPercent } of moves) {
    const duration = distanceMm / speedMmS * 1000;
    const parts = Math.ceil(duration / 500);
    count += parts;
    if (!(distanceMm > 0 && speedMmS > 0 && parts > 0 && count <= 10000 &&
        powerPercent >= 0 && powerPercent <= 100 && Number.isFinite(distance + distanceMm))) {
      throw new RangeError('Invalid simulated motion');
    }
    for (let i = 1; i <= parts; i++) {
      const endMs = elapsed + duration * (i / parts);
      const enqueueMs = Math.max(0, endMs - 600);
      if (enqueueMs >= cancelAtMs) break;
      segments.push({ enqueueMs, endMs, endMm: distance + distanceMm * (i / parts), powerPercent });
      peakMs = Math.max(peakMs, endMs - enqueueMs);
    }
    distance += distanceMm;
    elapsed += duration;
  }
  return {
    segments,
    peakMs,
    discarded: count - segments.length,
    remainingMs: Math.max(0, (segments[segments.length - 1]?.endMs ?? 0) - cancelAtMs),
  };
}

export function simulateArtisanLine(distanceMm: number, speedMmS: number, cancelAtMs = Infinity) {
  return simulateArtisanJob([{ distanceMm, speedMmS, powerPercent: 0 }], cancelAtMs);
}
