import { jobSource } from '../../utils/galvoSource';
import { useTranslation } from 'react-i18next';
import { RotateCcw } from 'lucide-react';
import { offlineSources, sourceLabels } from '../../canvas/previewSources';
import type { GalvoProfileSettings } from '../../types/machine';
import type { GalvoEntrySettings } from '../../types/project';
import { GalvoCutFields } from './GalvoCutFields';
import { NumberInput } from '../shared/NumberInput';

interface Props {
  bsl?: boolean;
  profile?: GalvoProfileSettings | null;
  settings?: GalvoEntrySettings | null;
  onChange: (settings: GalvoEntrySettings) => void;
}

export function GalvoEntryControls({ profile, settings, onChange, bsl = false }: Props) {
  const { t } = useTranslation();
  const sources = profile?.sources ?? offlineSources;
  const sourceFor = (id?: string | null) =>
    jobSource(id ? sources.find(source => source.id === id) : profile?.sources[0]);
  const source = sourceFor(settings?.source_id);
  const widths = source?.pulse_widths_ns;
  const width = settings?.pulse_width_ns;
  const frequency = settings?.frequency_khz;
  const sourceLabel = (option: (typeof sources)[number]) =>
    `${option.name || t(sourceLabels[option.kind])}${!option.name && option.id !== option.kind ? ` (${option.id})` : ''}`;
  // A layer with no source of its own uses the profile's first one, so show
  // that one as chosen. "Profile default" is only offered when it is unknown.
  const defaultSource = profile?.sources[0];
  const labelClass = 'flex items-center justify-between gap-2 text-xs text-bb-text-muted';
  const selectClass = 'rounded border border-bb-border bg-bb-input px-2 py-1 text-bb-text';

  function selectSource(id: string) {
    const next = sourceFor(id);
    const updated = { ...settings, source_id: id || null };
    if (width != null && profile && next && !next.pulse_widths_ns?.includes(width)) {
      updated.pulse_width_ns = null;
    }
    if (frequency != null && next && (
      (next.frequency_khz_min != null && frequency < next.frequency_khz_min) ||
      (next.frequency_khz_max != null && frequency > next.frequency_khz_max)
    )) {
      updated.frequency_khz = null;
    }
    onChange(updated);
  }

  return (
    <div className="grid gap-1" data-cut-control="advanced">
      <label className={labelClass}>
        {t('dialog.preview.galvo_source')}
        <select className={selectClass} value={settings?.source_id ?? defaultSource?.id ?? ''}
          onChange={event => selectSource(event.target.value)}>
          {!defaultSource && <option value="">{t('dialog.preview.source_default')}</option>}
          {settings?.source_id && !source && <option value={settings.source_id}>{settings.source_id}</option>}
          {sources.map(option => (
            <option key={option.id} value={option.id}>
              {sourceLabel(option)}
            </option>
          ))}
        </select>
      </label>
      {defaultSource && !settings?.source_id && <span className="text-xs text-bb-text-muted">
        {t('dialog.preview.source_default')} · {sourceLabel(defaultSource)}
      </span>}
      {!bsl && <GalvoCutFields settings={settings} source={source} onChange={onChange} />}
      {bsl && source?.default_frequency_khz != null && (
        <div className="flex items-center gap-1">
          <div className="min-w-0 flex-1">
            <NumberInput label={t('dialog.preview.galvo_frequency')}
              value={frequency ?? source.default_frequency_khz}
              min={source.frequency_khz_min} max={source.frequency_khz_max} step={0.1} commit="blur"
              onChange={frequency_khz => onChange({ ...settings, frequency_khz })} />
          </div>
          {frequency != null && (
            <button type="button" aria-label={t('dialog.preview.reset_galvo_frequency')}
              title={t('dialog.preview.reset_galvo_frequency')}
              onClick={() => onChange({ ...settings, frequency_khz: null })}>
              <RotateCcw size={14} />
            </button>
          )}
        </div>
      )}
      {bsl && (Boolean(widths?.length) || width != null) && (
        <label className={labelClass}>
          {t('dialog.preview.galvo_pulse_width')}
          <select className={selectClass} value={width ?? widths?.[0] ?? ''}
            onChange={e => onChange({ ...settings, pulse_width_ns: e.target.value ? Number(e.target.value) : null })}>
            {!widths?.length && <option value="">{t('dialog.preview.source_default')}</option>}
            {width != null && !widths?.includes(width) && <option value={width}>{width}</option>}
            {widths?.map(ns => <option key={ns} value={ns}>{ns}</option>)}
          </select>
        </label>
      )}
    </div>
  );
}
