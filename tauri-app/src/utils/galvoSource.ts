import type { GalvoProfileSettings, GalvoProfileSource } from '../types/machine';

/** Match GalvoSource::max_job_frequency_khz without editing the saved profile. */
export function jobSource(source?: GalvoProfileSource): GalvoProfileSource | undefined {
  const duration = source?.g3_pen_pulses?.pulse_width_us;
  if (source?.kind !== 'fiber' || source.g3_laser_mode === 3 || !duration || duration <= 0) return source;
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

// Match GalvoProfileSettings::numeric_mopa_width. Fixed sources and other
// controllers still need an exact match in their discrete lists.
export function numericMopaWidth(profile?: GalvoProfileSettings | null, source?: GalvoProfileSource) {
  return !!profile?.g3_import && !profile.other_bsl_machine &&
    source?.kind === 'fiber' && source.g3_laser_mode === 3 &&
    !!source.g3_pen_pulses && (source.pulse_widths_ns?.length ?? 0) > 1;
}

// A whole, nonzero SDK word shorter than one repetition period. The source
// may have narrower limits than these controller constraints.
export function maxPulseWidthNs(frequencyKhz?: number | null): number {
  if (!frequencyKhz || frequencyKhz <= 0) return 65535;
  // Match bsl_mopa_width_fits, including periods rounded to 48 MHz ticks.
  const ticks = Math.round(48_000 / Math.fround(frequencyKhz));
  return Math.min(65535, Math.ceil(1_000_000 / frequencyKhz) - 1,
    Math.ceil(ticks * 1000 / 48) - 1);
}

export function acceptsPulseWidth(profile: GalvoProfileSettings | null | undefined,
  source: GalvoProfileSource, width: number, frequencyKhz?: number | null) {
  if (source.kind === 'fiber' && source.g3_laser_mode === 3) {
    if (!Number.isInteger(width) || width < 1 || width > maxPulseWidthNs(frequencyKhz ?? source.default_frequency_khz)) return false;
    if (numericMopaWidth(profile, source)) return true;
  }
  return !!source.pulse_widths_ns?.includes(width);
}
