import { jobSource } from '../../utils/galvoSource';
import { useTranslation } from 'react-i18next';
import { RotateCcw } from '../../icons';
import { offlineSources, sourceLabels } from '../../canvas/previewSources';
import type { GalvoProfileSettings } from '../../types/machine';
import type { GalvoEntrySettings } from '../../types/project';
import { GalvoCutFields } from './GalvoCutFields';
import { NumberInput } from '../shared/NumberInput';
import { IconButton } from '../shared/IconButton';
import { Select } from '../shared/Select';
import type { SelectOption } from '../shared/Select';
import { Section } from '../shared/Panel';
import { CUT_BLOCK_SECTION_CLASS } from '../shared/panelAppearance';

interface Props {
  bsl?: boolean;
  /** Heading for the group (the Layers panel shows one; the test dialogs do not). */
  title?: string;
  /** Width of the number boxes, to line up with the rows around the group. */
  fieldWidthClassName?: string;
  profile?: GalvoProfileSettings | null;
  settings?: GalvoEntrySettings | null;
  onChange: (settings: GalvoEntrySettings) => void;
}

export function GalvoEntryControls({ profile, settings, onChange, bsl = false, title, fieldWidthClassName }: Props) {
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

  const sourceValue = settings?.source_id ?? defaultSource?.id ?? '';
  const sourceOptions: SelectOption[] = [
    ...(!defaultSource ? [{ value: '', label: t('dialog.preview.source_default') }] : []),
    ...(settings?.source_id && !source ? [{ value: settings.source_id, label: settings.source_id }] : []),
    ...sources.map(option => ({ value: option.id, label: sourceLabel(option) })),
  ];
  const widthValue = String(width ?? widths?.[0] ?? '');
  const widthOptions: SelectOption[] = [
    ...(!widths?.length ? [{ value: '', label: t('dialog.preview.source_default') }] : []),
    ...(width != null && !widths?.includes(width) ? [{ value: String(width), label: String(width) }] : []),
    ...(widths ?? []).map(ns => ({ value: String(ns), label: String(ns) })),
  ];

  const fields = (
    <>
      <Select
        label={t('dialog.preview.galvo_source')}
        value={sourceValue}
        options={sourceOptions}
        // Like a native select, picking the shown source again changes nothing.
        onChange={value => { if (value !== sourceValue) selectSource(value); }}
      />
      {defaultSource && !settings?.source_id && <span className="text-hint text-bb-text-muted">
        {t('dialog.preview.source_default')} · {sourceLabel(defaultSource)}
      </span>}
      {!bsl && <GalvoCutFields settings={settings} source={source} onChange={onChange} fieldWidthClassName={fieldWidthClassName} />}
      {bsl && source?.default_frequency_khz != null && (
        <div className="flex items-center gap-1">
          <div className="min-w-0 flex-1">
            <NumberInput label={t('dialog.preview.galvo_frequency')}
              value={frequency ?? source.default_frequency_khz}
              min={source.frequency_khz_min} max={source.frequency_khz_max} step={0.1} commit="blur"
              inputWidthClassName={fieldWidthClassName}
              onChange={frequency_khz => onChange({ ...settings, frequency_khz })} />
          </div>
          {frequency != null && (
            <IconButton
              size="xs"
              icon={<RotateCcw size={16} />}
              label={t('dialog.preview.reset_galvo_frequency')}
              onClick={() => onChange({ ...settings, frequency_khz: null })}
            />
          )}
        </div>
      )}
      {bsl && (Boolean(widths?.length) || width != null) && (
        <Select
          label={t('dialog.preview.galvo_pulse_width')}
          value={widthValue}
          options={widthOptions}
          onChange={value => {
            if (value === widthValue) return;
            onChange({ ...settings, pulse_width_ns: value ? Number(value) : null });
          }}
        />
      )}
    </>
  );

  return (
    <div className="grid gap-1" data-cut-control="advanced">
      {title ? <Section title={title} className={CUT_BLOCK_SECTION_CLASS}>{fields}</Section> : fields}
    </div>
  );
}
