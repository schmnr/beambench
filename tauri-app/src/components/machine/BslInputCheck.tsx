import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import { machineService } from '../../services/machineService';
import { BslResult } from './BslResult';
import { Cable, ChevronRight } from '../../icons';
import { ToolButton } from '../shared/ToolButton';
import { Button } from '../shared/Button';
import { BSL_SUMMARY, BSL_SUMMARY_CARET } from './bslUi';

const coverSteps = [
  'dialog.device_settings.bsl_read_cover_closed',
  'dialog.device_settings.bsl_read_cover_open',
  'dialog.device_settings.bsl_read_cover_reclosed',
] as const;
const positions = ['closed', 'open', 'reclosed'] as const;

const level = (mask: number, bit: number) => (mask >>> bit) & 1;
const hex = (mask: number) => '0x' + mask.toString(16).padStart(8, '0');

function changedInputBits(previous: number, current: number): number[] {
  const changes: number[] = [];
  for (let bit = 0; bit < 32; bit++) {
    if (level(previous, bit) !== level(current, bit)) changes.push(bit);
  }
  return changes;
}

export function BslInputCheck({ coverInputBit }: { coverInputBit?: number | null }) {
  const { t, i18n } = useTranslation();
  const [pending, setPending] = useState(false);
  const [error, setError] = useState('');
  const [reading, setReading] = useState<{
    mask: number; changedBits: string[] | null; time: Date;
  } | null>(null);
  const [coverMasks, setCoverMasks] = useState<number[]>([]);

  const [comparisonId, setComparisonId] = useState<string | null>(null);

  async function read(forCover: boolean) {
    setPending(true);
    setReading(null);
    setError('');
    try {
      const observed = forCover && configured;
      const capture = observed
        ? await machineService.observeBslCover(positions[coverMasks.length], coverInputBit, coverMasks.length ? comparisonId : null)
        : null;
      if (capture) setComparisonId(capture.comparison_id);
      const { input_mask, previous_mask } = capture ?? await machineService.readBslInputs();
      const last = coverMasks[coverMasks.length - 1];
      if (forCover) {
        // A fresh backend baseline means the session lost continuity between positions.
        const repeat = observed ? null : await machineService.readBslInputs();
        if ((last !== undefined && previous_mask !== last) ||
            (repeat && (repeat.previous_mask !== input_mask || repeat.input_mask !== input_mask))) {
          throw new Error(t('dialog.device_settings.bsl_cover_retry'));
        }
        setCoverMasks([...coverMasks, input_mask]);
      } else if (coverMasks.length > 0 && coverMasks.length < coverSteps.length &&
                 (previous_mask !== last || input_mask !== previous_mask)) {
        // An intervening manual read observed a transition outside the recorded steps.
        setCoverMasks([]);
        setError(t('dialog.device_settings.bsl_cover_retry'));
      }
      const changedBits = previous_mask === null ? null : changedInputBits(previous_mask, input_mask)
        .map(bit => `${bit} (${level(previous_mask, bit)} → ${level(input_mask, bit)})`);
      setReading({ mask: input_mask, changedBits, time: new Date() });
    } catch (e) {
      setCoverMasks([]);
      setError(localizeBackendMessage(backendErrorMessage(e)));
    } finally {
      setPending(false);
    }
  }

  const [closed, open, reclosed] = coverMasks;
  const complete = coverMasks.length === coverSteps.length;
  const bits = complete && closed === reclosed ? changedInputBits(closed, open) : [];
  const configured = coverInputBit != null && Number.isInteger(coverInputBit) && coverInputBit >= 0 && coverInputBit < 32;
  return <>
    <ToolButton label={t('dialog.device_settings.bsl_read_inputs')} icon={<Cable size={16} aria-hidden />}
      disabled={pending} onClick={() => void read(false)} />
    {(reading || error) && <BslResult title={t('dialog.device_settings.bsl_read_inputs')}>
      {reading && <div role="status">
      <p className="font-mono">{hex(reading.mask)}</p>
      {reading.changedBits && <p>{reading.changedBits.length
        ? t('dialog.device_settings.bsl_changed_inputs', { bits: reading.changedBits.join(', ') })
        : t('dialog.device_settings.bsl_inputs_unchanged')}</p>}
      <time dateTime={reading.time.toISOString()} className="text-bb-text-muted">
        {t('dialog.device_settings.bsl_last_read', { time: reading.time.toLocaleTimeString(i18n.language) })}
      </time>
      </div>}
      {error && <p role="alert" className="text-bb-warning-fg">{error}</p>}
    </BslResult>}
    <details className="group basis-full space-y-1.5">
      <summary className={BSL_SUMMARY}>
        <ChevronRight size={12} aria-hidden className={BSL_SUMMARY_CARET} />
        {t('dialog.device_settings.bsl_compare_cover')}
      </summary>
      {configured && <p>{t('dialog.device_settings.bsl_profile_cover_input', { port: coverInputBit + 1, bit: coverInputBit })}
        {coverMasks.length > 0 && <span className="ml-2 font-mono">{coverMasks.map(mask => level(mask, coverInputBit)).join(' → ')}</span>}
      </p>}
      <ol className="space-y-1">
        {coverSteps.map((step, index) => <li key={step} className="flex items-center gap-2">
          <Button wrap disabled={pending || index !== coverMasks.length}
            onClick={() => void read(true)}>{t(step)}</Button>
          {index < coverMasks.length && <span className="font-mono">{hex(coverMasks[index])}</span>}
        </li>)}
      </ol>
      {complete && <p role="status">{bits.length === 1 && (!configured || bits[0] === coverInputBit)
        ? t('dialog.device_settings.bsl_cover_bit', { bit: bits[0], closed: level(closed, bits[0]), open: level(open, bits[0]) })
        : t(configured ? 'dialog.device_settings.bsl_cover_input_inconclusive' : 'dialog.device_settings.bsl_cover_inconclusive')}</p>}
      {coverMasks.length > 0 && <Button wrap disabled={pending}
        onClick={() => { setCoverMasks([]); setError(''); }}>{t('dialog.device_settings.clear')}</Button>}
    </details>
  </>;
}
