import type { GalvoProfileSource } from '../types/machine';

/** Match GalvoSource::max_job_frequency_khz without editing the saved profile. */
export function jobSource(source?: GalvoProfileSource): GalvoProfileSource | undefined {
  const duration = source?.g3_pen_pulses?.pulse_width_us;
  if (source?.kind !== 'fiber' || !duration || duration <= 0) return source;
  let maximum = Math.min(source.frequency_khz_max ?? Infinity, 1000 / duration);
  // Match Rust next_down() for a positive frequency if the round trip
  // would give a period shorter than the source's saved pulse.
  if (maximum > 0 && 1000 / maximum < duration) {
    const value = new Float64Array([maximum]);
    const bits = new BigUint64Array(value.buffer);
    bits[0] -= BigInt(1);
    maximum = value[0];
  }
  return maximum === source.frequency_khz_max ? source : { ...source, frequency_khz_max: maximum };
}
