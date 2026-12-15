import { useTranslation } from 'react-i18next';
import { useState } from 'react';
import { invoke } from '../../../services/invoke';
import { Button } from '../../shared/Button';

type Mode = 'idle' | 'wait' | 'connect';
type Summary = {
  file: string; error?: string; in8?: number; inputOnly?: boolean;
  polls?: number; request?: number[]; reply?: number[];
  count?: number; counts?: number[]; listMatch?: boolean; exact?: boolean; idleMs?: number;
};
const modes: Mode[] = ['idle', 'wait', 'connect'];
const label = { idle: 'record', wait: 'runWait', connect: 'runConnect' };
const prompt = { idle: 'intro', wait: 'waitIntro', connect: 'connectIntro' };
const progress = { idle: 'progress', wait: 'waitProgress', connect: 'connectProgress' };

export function G3Idle({ disabled, onBack }: { disabled: boolean; onBack?: () => void }) {
  const { t } = useTranslation();
  const [mode, setMode] = useState<Mode>('idle');
  const [confirmed, setConfirmed] = useState(false);
  const [busy, setBusy] = useState(false);
  const [review, setReview] = useState(false);
  const [summary, setSummary] = useState<Summary>();
  const [error, setError] = useState('');
  const msg = (key: string) => t(`dialog.onboarding.g3.${key}`);
  function select(next: Mode) {
    setMode(next);
    setSummary(undefined);
    setConfirmed(false);
    setError('');
  }
  async function record(saved: boolean) {
    if (busy || disabled || (!saved && mode === 'wait' && !confirmed)) return;
    setBusy(true);
    setReview(saved);
    setSummary(undefined);
    setError('');
    setConfirmed(false);
    try {
      const result = await invoke<Summary>('g3_capture', {
        mode: saved ? `review-${mode}` : mode, confirmed: !saved && confirmed,
      });
      if (result.error) setError(result.error);
      else setSummary(result);
    } catch (cause) {
      setError(String(cause));
    } finally {
      setBusy(false);
    }
  }
  return (
    <section className="space-y-3 rounded-bb-control border border-bb-border p-3 text-label text-bb-text">
      <strong>{t('dialog.onboarding.g3.title')}</strong>
      <div className="flex flex-wrap gap-2">
        {modes.map((item) => (
          <Button key={item} tone={mode === item ? 'primary' : 'quiet'} aria-pressed={mode === item}
            disabled={busy} onClick={() => select(item)}>{msg(item)}</Button>
        ))}
      </div>
      <p>{msg(prompt[mode])}</p>
      {mode === 'wait' && (
        <label className="flex items-start gap-2">
          <input type="checkbox" checked={confirmed} disabled={busy || disabled}
            onChange={(event) => setConfirmed(event.target.checked)} />
          {t('dialog.onboarding.g3.confirm')}
        </label>
      )}
      <div className="flex flex-wrap gap-2">
        <Button busy={busy && !review} disabled={disabled || busy || (mode === 'wait' && !confirmed)}
          onClick={() => void record(false)}>{msg(label[mode])}</Button>
        {mode !== 'idle' && <Button disabled={disabled || busy} onClick={() => void record(true)}>{t('dialog.onboarding.g3.review')}</Button>}
        {onBack && <Button disabled={busy} onClick={onBack}>{t('dialog.onboarding.g3.back')}</Button>}
      </div>
      {busy && <p role="status">{review ? t('dialog.onboarding.g3.reviewProgress') : msg(progress[mode])}</p>}
      {error && <p role="alert" className="text-bb-warning-fg">{error}</p>}
      {summary && (
        <div role="status" className="space-y-1 break-words border-t border-bb-border pt-2">
          {review && <strong>{t('dialog.onboarding.g3.savedReview')}</strong>}
          {mode === 'idle' && summary.request && summary.reply ? (
            <>
              <p>{t('dialog.onboarding.g3.saved', { count: summary.polls, file: summary.file })}</p>
              <p>{summary.request.length + summary.reply.length === 0 ? t('dialog.onboarding.g3.match')
                : t('dialog.onboarding.g3.different', {
                  request: summary.request.join(', ') || t('dialog.onboarding.g3.none'),
                  reply: summary.reply.join(', ') || t('dialog.onboarding.g3.none'),
                })}</p>
              {summary.inputOnly && <p>{t('dialog.onboarding.g3.inputOnly')}</p>}
              {summary.in8 !== undefined && <p className="text-bb-warning-fg">
                {summary.in8 === 0 ? t('dialog.onboarding.g3.low') : summary.in8 === 1 ? t('dialog.onboarding.g3.inputHigh') : t('dialog.onboarding.g3.changed')}
              </p>}
            </>
          ) : (
            <>
              <p>{t('dialog.onboarding.g3.rows', { count: summary.count, file: summary.file })}</p>
              <p>{t('dialog.onboarding.g3.coverage', { counts: summary.counts?.join(' / ') })}</p>
              {mode === 'wait' && <>
                <p>{summary.listMatch ? t('dialog.onboarding.g3.waitMatch') : t('dialog.onboarding.g3.waitDiff')}</p>
                <p>{summary.exact ? t('dialog.onboarding.g3.exact') : t('dialog.onboarding.g3.notExact')}</p>
                {summary.idleMs !== undefined && <p>{t('dialog.onboarding.g3.stopped', { ms: summary.idleMs })}</p>}
              </>}
            </>
          )}
          <p>{mode === 'connect' ? t('dialog.onboarding.g3.hash') : t('dialog.onboarding.g3.pending')}</p>
        </div>
      )}
    </section>
  );
}
