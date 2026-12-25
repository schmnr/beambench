import type { GalvoProfileSettings, GalvoProfileSource, MachineProfile, MachineProfilePreset } from '../types/machine';

// A saved profile may have a restricted preset ID and an imported fiber
// source. Match the embedded catalog before connection capabilities refresh.
const statusOnlyIds = new Set([
  'cloudray_tr_uv', 'commarker_cox', 'commarker_omni_x', 'commarker_omni_xe',
  'monport_gm_pro_uv', 'monport_gm_uv', 'sculpfun_v12', 'sculpfun_v5',
  'xlaserlab_e3',
]);

export function bslStatusOnlyProfile(profile: Pick<MachineProfile, 'firmware_type' | 'preset_id' | 'galvo'>) {
  return profile.firmware_type.toLowerCase() === 'bsl' &&
    (statusOnlyIds.has(profile.preset_id ?? '') || !!profile.galvo?.sources.some(s => bslMarkingUnavailable(s.kind)));
}

function bslMarkingUnavailable(kind?: string) {
  return kind === 'uv' || kind === 'co2';
}

export function bslStatusOnlyPreset(preset: Partial<MachineProfilePreset>) {
  return preset.firmware_type === 'bsl' &&
    (statusOnlyIds.has(preset.id ?? '') || bslMarkingUnavailable(preset.source_capabilities?.source_kind));
}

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

/** The 16 legacy JCZ MOPA preset widths (ns), matching Rust `JCZ_MOPA_PRESET_WIDTHS_NS`. */
export const JCZ_MOPA_PRESET_WIDTHS_NS = [
  1, 2, 4, 6, 9, 13, 20, 30, 45, 55, 60, 80, 100, 150, 200, 250,
] as const;

/** Match `GalvoProfileSettings::is_jcz_mopa_source`. */
export function isJczMopaSource(profile?: GalvoProfileSettings | null, source?: GalvoProfileSource) {
  if (!source || source.kind !== 'fiber' || profile?.g3_import || profile?.other_bsl_machine || source.g3_laser_mode != null) {
    return false;
  }
  if (source.adjustable_pulse_width) return true;
  const widths = source.pulse_widths_ns;
  return !!widths && widths.length === JCZ_MOPA_PRESET_WIDTHS_NS.length
    && JCZ_MOPA_PRESET_WIDTHS_NS.every((w, i) => widths[i] === w);
}

// Match GalvoProfileSettings::numeric_mopa_width. Fixed sources and discrete
// lists still need an exact match in their preset list.
export function numericMopaWidth(profile?: GalvoProfileSettings | null, source?: GalvoProfileSource) {
  const g3Mopa = !!profile?.g3_import && !profile.other_bsl_machine &&
    source?.kind === 'fiber' && source.g3_laser_mode === 3 &&
    !!source.g3_pen_pulses && (source.pulse_widths_ns?.length ?? 0) > 1;
  return g3Mopa || isJczMopaSource(profile, source);
}

// A whole, nonzero controller word shorter than one repetition period.
// BSL also enforces 48 MHz tick rounding; JCZ checks `1_000_000 / freq_khz`.
export function maxPulseWidthNs(frequencyKhz?: number | null, bsl = true): number {
  if (!frequencyKhz || !Number.isFinite(frequencyKhz) || frequencyKhz <= 0) return 65535;
  let limit = Math.min(65535, Math.ceil(1_000_000 / frequencyKhz) - 1);
  while (limit > 0 && limit * frequencyKhz >= 1_000_000) limit -= 1;
  if (bsl) {
    const ticks = Math.round(48_000 / Math.fround(frequencyKhz));
    limit = Math.min(limit, Math.ceil(ticks * 1000 / 48) - 1);
  }
  return Math.max(0, limit);
}

export function acceptsPulseWidth(profile: GalvoProfileSettings | null | undefined,
  source: GalvoProfileSource, width: number, frequencyKhz?: number | null) {
  const freq = frequencyKhz ?? source.default_frequency_khz;
  if (source.kind === 'fiber' && source.g3_laser_mode === 3) {
    if (!Number.isInteger(width) || width < 1 || width > maxPulseWidthNs(freq, true)) return false;
    if (numericMopaWidth(profile, source)) return true;
  }
  if (isJczMopaSource(profile, source)) {
    return Number.isInteger(width) && width >= 1 && width <= maxPulseWidthNs(freq, false);
  }
  return !!source.pulse_widths_ns?.includes(width);
}
