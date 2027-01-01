// Offline, constant-speed straight lines only. There is no serial output.
// Cancellation leaves already queued motion in the model until it drains.
export function simulateArtisanLine(distanceMm: number, speedMmS: number, cancelAtMs = Infinity) {
  const duration = distanceMm / speedMmS * 1000;
  const count = Math.ceil(duration / 500);
  if (!(distanceMm > 0 && speedMmS > 0 && count > 0 && count <= 10000 && cancelAtMs >= 0)) {
    throw new RangeError('Invalid simulated motion');
  }
  const segments = [];
  let peakMs = 0;
  for (let i = 1; i <= count; i++) {
    const endMs = duration * (i / count);
    const enqueueMs = Math.max(0, endMs - 600);
    if (enqueueMs >= cancelAtMs) break;
    segments.push({ enqueueMs, endMs, endMm: distanceMm * (i / count) });
    peakMs = Math.max(peakMs, endMs - enqueueMs);
  }
  return {
    segments,
    peakMs,
    discarded: count - segments.length,
    remainingMs: Math.max(0, (segments[segments.length - 1]?.endMs ?? 0) - cancelAtMs),
  };
}
