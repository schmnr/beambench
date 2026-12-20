import type { TFunction } from 'i18next';
import type { GalvoProfileSettings } from '../types/machine';
import type { Layer } from '../types/project';

export type ProfileSource = GalvoProfileSettings['sources'][number];
export type PreviewSource = ProfileSource['kind'] | 'unknown';

// Project source IDs for preparing a two-source job before a profile exists.
export const offlineSources: ProfileSource[] = [
  { id: 'fiber', kind: 'fiber' },
  { id: 'diode', kind: 'diode' },
];

export const sourceColors: Record<PreviewSource, string> = {
  fiber: '#c56117',
  diode: '#327fce',
  co2: '#339471',
  uv: '#a458c6',
  unknown: '#808080',
};

export const sourceLabels = {
  fiber: 'controller_choice.galvo_source_fiber',
  diode: 'controller_choice.galvo_source_diode',
  co2: 'controller_choice.galvo_source_co2',
  uv: 'controller_choice.galvo_source_uv',
  unknown: 'dialog.preview.source_unknown',
} as const;

/** Shorten only factory names in job controls. Setup retains the hardware
 * description, and custom names and source IDs remain untouched. */
export function sourceDisplayName(source: ProfileSource, t: TFunction) {
  if (source.kind === 'fiber' && source.name === 'MOPA fiber (red)') {
    return t('controller_choice.galvo_source_fiber_red');
  }
  if (source.kind === 'diode' && source.name === 'Blue diode') {
    return t('controller_choice.galvo_source_blue_diode');
  }
  return source.name;
}

/** True when any cut entry carries a galvo source, frequency, pulse width or timing. */
export function projectUsesGalvoSettings(layers: Layer[]): boolean {
  return layers.some(layer => layer.entries.some(entry => {
    const galvo = entry.galvo;
    return Boolean(galvo) && (
      galvo!.source_id != null || galvo!.frequency_khz != null ||
      galvo!.pulse_width_ns != null || galvo!.timing != null ||
      Boolean(galvo!.wait_before_s) || Boolean(galvo!.wait_after_s)
    );
  }));
}

export function previewSourceLookup(layers: Layer[], profile?: GalvoProfileSettings | null) {
  const sources = profile?.sources ?? offlineSources;
  const kinds = new Map(sources.map(source => [source.id, source.kind]));
  const byLayer = new Map(layers.map(layer => {
    const entries = new Map<string, PreviewSource>();
    for (const entry of layer.entries) {
      const id = entry.galvo?.source_id ?? profile?.sources[0]?.id;
      entries.set(entry.id, (id && kinds.get(id)) || 'unknown');
    }
    // The planner uses the primary entry when a plan segment has an empty ID.
    const primary = layer.entries[0];
    if (primary) entries.set('', entries.get(primary.id)!);
    return [layer.id, entries] as const;
  }));
  return (layerId: string, entryId?: string): PreviewSource =>
    entryId === undefined ? 'unknown' : byLayer.get(layerId)?.get(entryId) ?? 'unknown';
}
