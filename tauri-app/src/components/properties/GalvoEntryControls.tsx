import { acceptsPulseWidth, jobSource, numericMopaWidth } from '../../utils/galvoSource';
import { useTranslation } from 'react-i18next';
import { RotateCcw } from '../../icons';
import { offlineSources, sourceDisplayName, sourceLabels } from '../../canvas/previewSources';
import type { GalvoProfileSettings } from '../../types/machine';
import type { GalvoEntrySettings, GalvoWobble } from '../../types/project';
import type { DisplayUnit } from '../../utils/lengthUnits';
import type { SpeedTimeUnit } from '../../utils/speedUnits';
import { displayToMm, labelWithUnit, lengthUnitLabel, mmToDisplay, roundDisplayLength } from '../../utils/lengthUnits';
import { Toggle } from '../shared/Toggle';
import { GalvoCutFields, MopaWidthInput } from './GalvoCutFields';
import { GalvoTimingFields } from './GalvoTimingFields';
import { NumberInput } from '../shared/NumberInput';
import { IconButton } from '../shared/IconButton';
import { Select } from '../shared/Select';
import type { SelectOption } from '../shared/Select';
import { Section } from '../shared/Panel';
import { CUT_BLOCK_SECTION_CLASS } from '../shared/panelAppearance';

interface Props {
  bsl?: boolean;
  fixedSource?: boolean;
  /** Highest rate applied to a fixed pen during a Material Test. */
  widthFrequencyKhz?: number;
  onWidthError?: (message: string | null) => void;
  /** Heading for the group (the Layers panel shows one; the test dialogs do not). */
  title?: string;
  /** Width of the number boxes, to line up with the rows around the group. */
  fieldWidthClassName?: string;
  profile?: GalvoProfileSettings | null;
  settings?: GalvoEntrySettings | null;
  onChange: (settings: GalvoEntrySettings) => void;
  /** Offer wobble. Available on Line, Fill, and 3D Sliced entries. */
  wobble?: boolean;
  /** Offer the folded Timing group: jump speed and the delays around each mark. */
  timing?: boolean;
  /** Offer a wait before and after the sub-layer, inside the timing group. */
  waits?: boolean;
  displayUnit?: DisplayUnit;
  speedTimeUnit?: SpeedTimeUnit;
}

/** Starting values and limits, matching the planner's. */
export const DEFAULT_GALVO_WOBBLE: GalvoWobble = { enabled: false, diameter_mm: 0.2, step_mm: 0.05 };
const WOBBLE_DIAMETER_MM = { min: 0.01, max: 5 };
const WOBBLE_STEP_MM = { min: 0.005, max: 5 };

export function GalvoEntryControls({ fixedSource = false, profile, settings, onChange, widthFrequencyKhz, onWidthError, bsl = false, title, fieldWidthClassName, wobble: offerWobble = false, timing: offerTiming = false, waits: offerWaits = false, displayUnit = 'mm', speedTimeUnit = 'minutes' }: Props) {
  const { t } = useTranslation();
  const sources = profile?.sources ?? offlineSources;
  const sourceFor = (id?: string | null) =>
    jobSource(id ? sources.find(source => source.id === id) : profile?.sources[0]);
  const source = sourceFor(settings?.source_id);
  const widths = source?.pulse_widths_ns;
  const width = settings?.pulse_width_ns;
  const numericWidth = numericMopaWidth(profile, source);
  const bslNumericWidth = bsl && numericWidth;
  const jczNumericWidth = !bsl && numericWidth;
  const widthRangeUnknown = source?.kind === 'fiber' &&
    profile?.g3_import?.unresolved.includes('sources.fiber.pulse_widths_ns (hardware range)');
  const frequency = settings?.frequency_khz;
  const sourceLabel = (option: (typeof sources)[number]) =>
    `${sourceDisplayName(option, t) || t(sourceLabels[option.kind])}${!option.name && option.id !== option.kind ? ` (${option.id})` : ''}`;
  // A layer with no source of its own uses the profile's first one, so show
  // that one as chosen. "Profile default" is only offered when it is unknown.
  const defaultSource = profile?.sources[0];
  function selectSource(id: string) {
    const next = sourceFor(id);
    const updated = { ...settings, source_id: id || null };
    if (width != null && profile && next && !acceptsPulseWidth(profile, next, width, frequency)) {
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
    ...[...(widths ?? [])].sort((a, b) => a - b).map(ns => ({ value: String(ns), label: String(ns) })),
  ];

  const wobble = { ...DEFAULT_GALVO_WOBBLE, ...settings?.wobble };
  const setWobble = (change: Partial<GalvoWobble>) => onChange({ ...settings, wobble: { ...wobble, ...change } });
  const wobbleLength = (key: 'diameter_mm' | 'step_mm', label: string, range: { min: number; max: number }) => (
    <NumberInput commit="blur"
      label={labelWithUnit(label, lengthUnitLabel(displayUnit))}
      value={roundDisplayLength(mmToDisplay(wobble[key], displayUnit), displayUnit)}
      min={mmToDisplay(range.min, displayUnit)} max={mmToDisplay(range.max, displayUnit)}
      step={displayUnit === 'inches' ? 0.0005 : 0.01}
      inputWidthClassName={fieldWidthClassName}
      onChange={value => setWobble({ [key]: displayToMm(value, displayUnit) })} />
  );
  const wobbleDiameter = wobbleLength('diameter_mm', t('panels.sub_layer_stack.galvo_wobble_diameter'), WOBBLE_DIAMETER_MM);
  const wobbleStep = wobbleLength('step_mm', t('panels.sub_layer_stack.galvo_wobble_step'), WOBBLE_STEP_MM);

  const fields = (
    <>
      {fixedSource && source ? <span className="text-hint">{sourceLabel(source)}</span> : <Select wrapLabel
        label={t('dialog.preview.galvo_source')}
        value={sourceValue}
        options={sourceOptions}
        onChange={selectSource}
      />}
      {!bsl && (
        <GalvoCutFields
          settings={settings}
          source={source}
          onChange={onChange}
          fieldWidthClassName={fieldWidthClassName}
          numericPulseWidth={jczNumericWidth}
          widthFrequencyKhz={widthFrequencyKhz}
          onWidthError={onWidthError}
        />
      )}
      {bsl && source?.default_frequency_khz != null && (
        <div className="flex items-center gap-1">
          <div className="min-w-0 flex-1">
            <NumberInput wrapLabel label={t('dialog.preview.galvo_frequency')}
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
      {bslNumericWidth ? (
        <MopaWidthInput
          label={t('dialog.preview.galvo_pulse_width')}
          saved={width}
          defaultWidth={widths?.[0]}
          key={sourceValue}
          frequency={widthFrequencyKhz ?? frequency ?? source?.default_frequency_khz}
          onErrorChange={onWidthError}
          fieldWidthClassName={fieldWidthClassName}
          onChange={pulse_width_ns => onChange({ ...settings, pulse_width_ns })}
        />
      ) : bsl && source?.kind !== 'uv' && (Boolean(widths?.length) || width != null) && (
        <Select wrapLabel
          label={t('dialog.preview.galvo_pulse_width')}
          value={widthValue}
          options={widthOptions}
          onChange={value => onChange({ ...settings, pulse_width_ns: value ? Number(value) : null })}
        />
      )}
      {numericWidth ? (
        <p className="text-hint text-bb-text-muted">{t('dialog.preview.galvo_width_numeric_hint')}</p>
      ) : bsl && !!widths?.length && widthRangeUnknown && (
        <p className="text-hint text-bb-text-muted">{t('dialog.preview.galvo_width_list_hint')}</p>
      )}
      {offerWobble && (
        <>
          <Toggle label={t('panels.sub_layer_stack.galvo_wobble')}
            checked={wobble.enabled}
            onChange={enabled => setWobble({ enabled })} />
          {wobble.enabled && (
            <>
              <div className="grid grid-cols-2 gap-x-3 gap-y-[7px]">
                {wobbleDiameter}
                {wobbleStep}
              </div>
              {wobble.step_mm > wobble.diameter_mm && <span className="text-hint text-bb-text-muted">
                {t('panels.sub_layer_stack.galvo_wobble_gap_hint')}
              </span>}
            </>
          )}
        </>
      )}
      {offerTiming && (
        <GalvoTimingFields
          machineTiming={profile?.timing}
          settings={settings}
          onChange={onChange}
          bsl={bsl}
          waits={offerWaits}
          fieldWidthClassName={fieldWidthClassName}
          displayUnit={displayUnit}
          speedTimeUnit={speedTimeUnit}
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
