import type { GalvoProfileSource } from '../types/machine';

/** Match GalvoSource::max_job_frequency_khz without editing the saved profile. */
export function jobSource(source?: GalvoProfileSource): GalvoProfileSource | undefined {
  const duration = source?.g3_pen_pulses?.pulse_width_us;
  if (source?.kind !== 'fiber' || !duration || duration <= 0) return source;
  const maximum = Math.min(source.frequency_khz_max ?? Infinity, 1000 / duration);
  return maximum === source.frequency_khz_max ? source : { ...source, frequency_khz_max: maximum };
}
