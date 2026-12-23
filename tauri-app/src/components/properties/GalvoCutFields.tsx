import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import type { GalvoProfileSource } from '../../types/machine';
import type { GalvoEntrySettings } from '../../types/project';
import { maxPulseWidthNs } from '../../utils/galvoSource';
import { NumberStepper } from '../shared/NumberStepper';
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
  numericPulseWidth = false,
  widthFrequencyKhz,
  onWidthError,
}: {
  settings: GalvoEntrySettings | null | undefined;
  /** The source this entry resolves to, when the active machine knows it. */
  source: GalvoProfileSource | undefined;
  onChange: (settings: GalvoEntrySettings) => void;
  /** Width of the frequency box, to line up with the rows around it. */
  fieldWidthClassName?: string;
  /** Accept arbitrary validated integer ns Q-pulse widths (JCZ MOPA). */
  numericPulseWidth?: boolean;
  /** Optional upper-bound frequency override (e.g. Material Test sweep). */
  widthFrequencyKhz?: number;
  onWidthError?: (message: string | null) => void;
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
          <input type="number"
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
      {numericPulseWidth ? (
        <div data-cut-control="advanced">
          <MopaWidthInput
            bsl={false}
            label={t('panels.sub_layer_stack.galvo_pulse_width')}
            saved={savedWidth}
            defaultWidth={widths[0]}
            frequency={widthFrequencyKhz ?? saved ?? source?.default_frequency_khz}
            fieldWidthClassName={fieldWidthClassName}
            onErrorChange={onWidthError}
            onChange={(pulse_width_ns) => onChange({ ...settings, pulse_width_ns })}
          />
        </div>
      ) : offered.length > 0 && (
        <div data-cut-control="advanced">
          <Select
            label={t('panels.sub_layer_stack.galvo_pulse_width')}
            value={widthValue}
            options={widthOptions}
            onChange={(value) => {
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

/** A blank marks the inherited width. Never round or clamp a typed laser setting. */
export function MopaWidthInput({
  label, saved, defaultWidth, inheritedWidth, placeholder, frequency, bsl = true,
  fieldWidthClassName = 'w-24', onChange, onErrorChange,
}: {
  label: string;
  saved?: number | null;
  defaultWidth?: number;
  /** Cleanup inherits the layer width while displaying "Same as layer". */
  inheritedWidth?: number;
  placeholder?: string;
  frequency?: number | null;
  /** True for BSL 48 MHz tick check; false for JCZ `1_000_000 / freq_khz` period check. */
  bsl?: boolean;
  fieldWidthClassName?: string;
  onChange: (value: number | null) => void;
  onErrorChange?: (message: string | null) => void;
}) {
  const { t } = useTranslation();
  const [draft, setDraft] = useState<string | null>(null);
  const [rejected, setRejected] = useState(false);
  const max = maxPulseWidthNs(frequency, bsl);
  const fallback = defaultWidth ?? inheritedWidth;
  const value = draft === null ? saved ?? fallback : draft === '' ? fallback : Number(draft);
  // Recheck the displayed width even when only the repetition rate changed.
  const invalid = value != null && (!Number.isInteger(value) || value < 1 || value > max);
  const error = invalid
    ? t('dialog.preview.galvo_width_range', { max })
    : rejected ? t('dialog.preview.galvo_width_pending') : null;

  function cancel() {
    setDraft(null);
    setRejected(false);
  }
  useEffect(cancel, [saved, defaultWidth]);
  useEffect(() => {
    onErrorChange?.(error);
    return () => onErrorChange?.(null);
  }, [error, onErrorChange]);

  function commit(input: HTMLInputElement) {
    if (draft === null && input.dataset.stepping !== 'true') return;
    if (!input.validity.valid) {
      setDraft(input.value);
      setRejected(true);
      return;
    }
    const next = input.value === '' ? null : input.valueAsNumber;
    cancel();
    if (next !== (saved ?? null)) onChange(next);
  }
  return (
    <Field label={label} error={error ?? undefined}>
      <NumberStepper min={1} max={max} step={1} aria-label={label}
        className={`${NULLABLE_NUMBER_CLASS} ${fieldWidthClassName}`}
        value={draft ?? String(saved ?? defaultWidth ?? '')}
        placeholder={placeholder}
        onChange={(event) => {
          setRejected(false);
          if (event.target.dataset.stepping === 'true') commit(event.target);
          else setDraft(event.target.value);
        }}
        onBlur={(event) => commit(event.currentTarget)}
        onKeyDown={(event) => {
          if (event.key === 'Escape' || event.key === 'Enter') {
            event.preventDefault();
            event.stopPropagation();
            if (event.key === 'Escape') cancel();
            else commit(event.currentTarget);
          }
        }}
      />
    </Field>
  );
}
