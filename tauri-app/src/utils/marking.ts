import type { MachineProfile } from '../types/machine';
import type { CutEntry, CutEntryTemplate, Layer } from '../types/project';
import type { PreviewData } from '../types/preview';
import { machineCapabilities } from './machineCapabilities';

/** Resolve the same defaults as the planner when capturing a reusable recipe. */
export function pinSource<T extends CutEntryTemplate>(entry: T, profile?: MachineProfile | null): T {
  const source = machineCapabilities(profile).source(entry.galvo);
  if (!source) return entry;
  return { ...entry, galvo: {
    ...entry.galvo,
    source_id: source.id,
    frequency_khz: entry.galvo?.frequency_khz ?? source.default_frequency_khz,
    pulse_width_ns: entry.galvo?.pulse_width_ns ?? source.pulse_widths_ns?.[0],
  } };
}

export const khz = (value: number) => value + ' kHz';
export const ns = (value: number) => value + ' ns';

export interface MarkingRow { layer: Layer; entry: CutEntry }

/** The preview is grouped by layer. Sort entries by their first actual mark,
 * keeping one row per entry even for many passes or thousands of contours. */
export function markingRows(layers: Layer[], preview?: PreviewData, used?: Set<string>): MarkingRow[] {
  if (!preview) return layers.flatMap(layer =>
    layer.enabled && !layer.is_tool_layer && (!used || used.has(layer.id))
      ? layer.entries.filter(e => e.output_enabled !== false).map(entry => ({ layer, entry }))
      : []);
  const byId = new Map(layers.map(layer => [layer.id, layer]));
  const rows: (MarkingRow & { sequence: number })[] = [];
  for (const plan of preview.layers) {
    const layer = byId.get(plan.layer_id);
    if (!layer) continue;
    const first = new Map<string, number>();
    for (const paths of [plan.vector_paths, plan.raster_regions]) {
      for (const path of paths) {
        const id = path.cut_entry_id ?? (layer.entries.length === 1 ? layer.entries[0].id : undefined);
        if (id) first.set(id, Math.min(path.sequence, first.get(id) ?? Infinity));
      }
    }
    for (const entry of layer.entries) {
      const sequence = first.get(entry.id);
      if (sequence != null) rows.push({ layer, entry, sequence });
    }
  }
  return rows.sort((a, b) => a.sequence - b.sequence);
}
