import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import type { GalvoProfileSource } from '../../types/machine';
import type { GalvoEntrySettings } from '../../types/project';

const INPUT_CLASS = 'rounded border border-bb-border bg-bb-input px-2 py-1 text-bb-text';

/**
 * Frequency and pulse width of one cut entry on a galvo machine. Leaving a
 * field empty uses the laser source's own default.
 */
export function GalvoCutFields({
  settings,
  source,
  onChange,
}: {
  settings: GalvoEntrySettings | null | undefined;
  /** The source this entry resolves to, when the active machine knows it. */
  source: GalvoProfileSource | undefined;
  onChange: (settings: GalvoEntrySettings) => void;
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

  return (
    <>
      <label className="flex items-center gap-2 text-xs text-bb-text-muted" data-cut-control="advanced">
        {t('panels.sub_layer_stack.galvo_frequency')}
        <input
          type="number"
          className={`${INPUT_CLASS} w-20`}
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
      </label>
      {offered.length > 0 && (
        <label className="flex items-center gap-2 text-xs text-bb-text-muted" data-cut-control="advanced">
          {t('panels.sub_layer_stack.galvo_pulse_width')}
          <select
            className={INPUT_CLASS}
            value={savedWidth === null ? '' : String(savedWidth)}
            onChange={(event) =>
              onChange({
                ...settings,
                pulse_width_ns: event.target.value === '' ? null : Number(event.target.value),
              })
            }
          >
            <option value="">
              {t('dialog.preview.source_default')}{widths.length ? ` (${widths[0]})` : ''}
            </option>
            {offered.map((width) => (
              <option key={width} value={width}>
                {width}
              </option>
            ))}
          </select>
        </label>
      )}
    </>
  );
}
