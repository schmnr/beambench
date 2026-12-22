import type { GcodeLaserSource, MachineProfile } from '../types/machine';
import type { Layer, ProjectObject } from '../types/project';

/** True only when the profile defines two or more selectable G-code laser sources. */
export function isMultiSourceGcodeProfile(profile?: MachineProfile | null): boolean {
  return (profile?.gcode_sources?.length ?? 0) > 1;
}

/** First source marked `visible_for_framing`, if any. */
export function visibleFramingGcodeSource(
  profile?: MachineProfile | null,
): GcodeLaserSource | undefined {
  return profile?.gcode_sources?.find((source) => source.visible_for_framing);
}

/** Default G-code source for entries without an explicit `gcode_source_id`. */
export function defaultGcodeSource(
  profile?: MachineProfile | null,
): GcodeLaserSource | undefined {
  return visibleFramingGcodeSource(profile) ?? profile?.gcode_sources?.[0];
}

export interface ResolvedGcodeSource {
  source: GcodeLaserSource | undefined;
  isUnknown: boolean;
  isDefault: boolean;
}

/** Resolve one cut entry's `gcode_source_id` against a profile's sources. */
export function resolveEntryGcodeSource(
  profile: MachineProfile | null | undefined,
  sourceId?: string | null,
): ResolvedGcodeSource {
  const sources = profile?.gcode_sources ?? [];
  if (sources.length === 0) {
    return { source: undefined, isUnknown: false, isDefault: true };
  }
  if (!sourceId) {
    return { source: defaultGcodeSource(profile), isUnknown: false, isDefault: true };
  }
  const found = sources.find((candidate) => candidate.id === sourceId);
  if (found) {
    return { source: found, isUnknown: false, isDefault: false };
  }
  return { source: undefined, isUnknown: true, isDefault: false };
}

/** Display label for a G-code source, including wavelength if not already in its name. */
export function formatGcodeSourceLabel(source: GcodeLaserSource): string {
  const wavelengthToken = `${source.wavelength_nm}`;
  if (source.name.includes(wavelengthToken)) {
    return source.name;
  }
  return `${source.name} (${source.wavelength_nm} nm)`;
}

export interface ProjectGcodeSourceSummary {
  sources: GcodeLaserSource[];
  unknownSourceIds: string[];
  hasInvisible: boolean;
  hasInvisibleOnly: boolean;
  visibleFramingSource: GcodeLaserSource | undefined;
}

/** Summarize which G-code laser sources the project's active output layers use. */
export function activeProjectGcodeSources(
  profile: MachineProfile | null | undefined,
  layers: Layer[],
  objects?: ProjectObject[],
): ProjectGcodeSourceSummary {
  const visibleFramingSource = visibleFramingGcodeSource(profile);
  if (!isMultiSourceGcodeProfile(profile)) {
    return {
      sources: [],
      unknownSourceIds: [],
      hasInvisible: false,
      hasInvisibleOnly: false,
      visibleFramingSource,
    };
  }

  const usedLayerIds =
    objects && objects.length > 0
      ? new Set(objects.filter((obj) => obj.visible !== false).map((obj) => obj.layer_id))
      : null;

  const seenIds = new Set<string>();
  const sources: GcodeLaserSource[] = [];
  const unknownSet = new Set<string>();

  for (const layer of layers) {
    if (!layer.enabled || layer.is_tool_layer) continue;
    if (usedLayerIds && !usedLayerIds.has(layer.id)) continue;
    for (const entry of layer.entries) {
      if (entry.output_enabled === false) continue;
      const resolved = resolveEntryGcodeSource(profile, entry.gcode_source_id);
      if (resolved.isUnknown && entry.gcode_source_id) {
        unknownSet.add(entry.gcode_source_id);
      } else if (resolved.source && !seenIds.has(resolved.source.id)) {
        seenIds.add(resolved.source.id);
        sources.push(resolved.source);
      }
    }
  }

  const hasInvisible = sources.some((source) => !source.visible_for_framing);
  const hasInvisibleOnly = sources.length > 0 && sources.every((source) => !source.visible_for_framing);

  return {
    sources,
    unknownSourceIds: [...unknownSet],
    hasInvisible,
    hasInvisibleOnly,
    visibleFramingSource,
  };
}
