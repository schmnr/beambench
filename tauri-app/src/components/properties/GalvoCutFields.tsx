import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import type { GalvoProfileSource } from '../../types/machine';
import type { GalvoEntrySettings } from '../../types/project';
import { Field } from '../shared/Field';
import { Select } from '../shared/Select';
import type { SelectOption } from '../shared/Select';

/** The number box look of the shared NumberInput, for a box that may be left empty. */
export const NULLABLE_NUMBER_CLASS =
  'h-bb-control rounded-bb-control border border-bb-control-border bg-bb-input px-2 text-right text-label tabular-nums text-bb-text transition-colors placeholder:text-bb-text-dim hover:border-bb-text-muted';

/**
 * Frequency and pulse width of one cut entry on a galvo machine. Leaving a
 * field empty uses the laser source's own default.
 */
export function GalvoCutFields({
  settings,
  source,
  onChange,
  fieldWidthClassName = 'w-20',
}: {
  settings: GalvoEntrySettings | null | undefined;
  /** The source this entry resolves to, when the active machine knows it. */
  source: GalvoProfileSource | undefined;
  onChange: (settings: GalvoEntrySettings) => void;
  /** Width of the frequency box, to line up with the rows around it. */
  fieldWidthClassName?: string;
}) {
  const { t } = useTranslation();
  const saved = settings?.frequency_khz ?? null;
  const [draft, setDraft] = useState<string | null>(null);
  useEffect(() => setDraft(null), [saved]);

  const min = source?.frequency_khz_min;
  const max = source?.frequency_khz_max;
  const commitFrequency = () => {
    if (draft === null) return;
    setDraft(null);
    const text = draft.trim();
    let next: number | null = null;
    if (text !== '') {
      next = Number(text);
      if (!Number.isFinite(next) || next <= 0) return;
      if (min !== undefined) next = Math.max(min, next);
      if (max !== undefined) next = Math.min(max, next);
    }
    if (next !== saved) onChange({ ...settings, frequency_khz: next });
  };

  const widths = source?.pulse_widths_ns ?? [];
  const savedWidth = settings?.pulse_width_ns ?? null;
  // Keep a saved width selectable so it can be seen and cleared.
  const offered = savedWidth !== null && !widths.includes(savedWidth) ? [savedWidth, ...widths] : widths;
  const widthValue = String(savedWidth ?? widths[0] ?? '');
  const widthOptions: SelectOption[] = [
    ...(widths.length === 0 ? [{ value: '', label: t('dialog.preview.source_default') }] : []),
    ...offered.map((width) => ({ value: String(width), label: String(width) })),
  ];

  return (
    <>
      <div data-cut-control="advanced">
        <Field label={t('panels.sub_layer_stack.galvo_frequency')}>
          <input
            type="number"
            className={`${NULLABLE_NUMBER_CLASS} ${fieldWidthClassName}`}
            value={draft ?? (saved === null ? '' : String(saved))}
            placeholder={source?.default_frequency_khz === undefined ? '' : String(source.default_frequency_khz)}
            min={min}
            max={max}
            step="any"
            onChange={(event) => setDraft(event.target.value)}
            onBlur={commitFrequency}
            onKeyDown={(event) => {
              if (event.key === 'Enter') commitFrequency();
            }}
          />
        </Field>
      </div>
      {offered.length > 0 && (
        <div data-cut-control="advanced">
          <Select
            label={t('panels.sub_layer_stack.galvo_pulse_width')}
            value={widthValue}
            options={widthOptions}
            onChange={(value) => {
              // Like a native select, picking the shown width again changes nothing.
              if (value === widthValue) return;
              onChange({
                ...settings,
                pulse_width_ns: value === '' ? null : Number(value),
              });
            }}
          />
        </div>
      )}
    </>
  );
}
