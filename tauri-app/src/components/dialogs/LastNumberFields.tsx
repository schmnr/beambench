import { useTranslation } from 'react-i18next';
import type { VariableTextSource } from '../../types/variableText';
import { NumberInput } from '../shared/NumberInput';

/**
 * The optional end of a run of serial numbers: a tick and the last number.
 * After that number has been engraved, Start is refused until the user sets
 * a new number.
 */
export function LastNumberFields({ source, onChange }: {
  source: VariableTextSource;
  onChange: (last: number | null) => void;
}) {
  const { t } = useTranslation();
  const stops = source.last !== null && source.last !== undefined;
  return (
    <>
      <label className="flex items-center gap-2 text-label text-bb-text">
        <input type="checkbox" data-testid="stop-at-last" checked={stops}
          onChange={(event) => onChange(event.target.checked ? source.current ?? 1 : null)} />
        {t('panels.variable_text.stop_at_last')}
      </label>
      {stops && (
        <NumberInput label={t('panels.variable_text.last_number')} testId="last-number"
          value={source.last ?? 0} min={-1e9} max={1e9} onChange={(value) => onChange(Math.round(value))} />
      )}
    </>
  );
}
