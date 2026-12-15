import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { feedbackService } from '../../services/feedbackService';
import {
  assessFirstUse, checks, type PhysicalChecks,
  alreadyOffered,
  arm,
  decline,
  discard,
  identity,
  lastDiscovery,
  reportInput,
  useFirstUse,
  type Observation,
} from '../../services/firstUse';
import { useMachineStore } from '../../stores/machineStore';
import { Button } from '../shared/Button';
import type { FeedbackReportInput } from '../../types/feedback';

const field = 'w-full min-w-0 rounded-bb-control bg-bb-bg px-2 py-1 text-label';
const box = 'space-y-2 rounded-bb-control border border-bb-border p-2 text-label text-bb-text';
const outcomes: Observation[] = ['unobserved', 'matched', 'different', 'noOutput'];

export function FirstUsePanel() {
  const { t } = useTranslation();
  const { armed, series, current, review, revision } = useFirstUse();
  const runtime = useMachineStore((s) => s.firstUseRuntime);
  const active = useMachineStore((s) => s.activeProfileId);
  const profile = useMachineStore((s) => s.profiles.find((p) => p.id === active));
  const ready = useMachineStore(
    (s) => s.sessionState === 'ready' && !s.connectionPreview && !s.activeJobPurpose,
  );
  const [again, repeat] = useState(-1);
  const [receipt, show] = useState('');
  useEffect(()=>{
    if(armed&&(!runtime||!active||identity(active,runtime,profile?.preset_id,profile?.preset_version).key!==armed.key||
      (profile?.preset_id??null)!==armed.preset))arm();
  },[armed,runtime,active,profile]);
  if (review) return <Review key={review.start} onSent={show} />;
  if (current)
    return (
      <p className={box} role="status">
        {t('firstUse.collecting')}
      </p>
    );
  if (receipt && !armed)
    return (
      <div className={box} role="status">
        {t('firstUse.sent', { id: receipt })}
        <Button onClick={() => show('')}>{t('firstUse.close')}</Button>
      </div>
    );
  if (
    !ready ||
    !runtime ||
    !active ||
    profile?.cnc_machine ||
    runtime.product_tier === 'unavailable'
  )
    return null;
  const id = identity(active, runtime, profile?.preset_id, profile?.preset_version);
  if (armed)
    return (
      <div className={box}>
        <p>{series?t('firstUse.seriesLeft',{remaining:series.left}):t('firstUse.armed')}</p>
        <Button onClick={() => arm()}>{t('firstUse.cancel')}</Button>
      </div>
    );
  if (again !== revision && (alreadyOffered(id) || runtime.product_tier === 'supported')) {
    return <Button onClick={() => repeat(revision)}>{t('firstUse.again')}</Button>;
  }
  return (
    <div className={box}>
      <strong>{t('firstUse.offer')}</strong>
      <p>{t('firstUse.info')}</p>
      <div className="flex flex-wrap gap-2">
        <Button
          onClick={() => {
            repeat(-1);
            arm(id);
          }}
        >
          {t('firstUse.optIn')}
        </Button>
        {runtime.product_tier==='experimental'&&<Button onClick={()=>{repeat(-1);arm(id,true);}}>
          {t('firstUse.series')}
        </Button>}
        <Button
          onClick={() => {
            repeat(-1);
            decline(id);
          }}
        >
          {t('firstUse.skip')}
        </Button>
      </div>
    </div>
  );
}

function Review({ onSent }: { onSent: (id: string) => void }) {
  const { t } = useTranslation();
  const { review: r, traffic, reading } = useFirstUse();
  const [observed, choose] = useState<Observation>('unobserved');
  const [physical,setPhysical]=useState<PhysicalChecks>({});
  const [notes, edit] = useState('');
  const [raw, include] = useState(false);
  const [link, change] = useState('');
  const [busy, lock] = useState(false);
  const [notice, notify] = useState('');
  const [prepared, prepare] = useState<{ input: FeedbackReportInput; body: unknown }>();
  const [approved, approve] = useState(false);
  const prior = lastDiscovery();
  if (!r) return null;
  const reset = () => {
    prepare(undefined);
    approve(false);
    notify('');
  };
  const preview = async () => {
    lock(true);
    reset();
    try {
      const input = reportInput(r, traffic, observed, notes, raw, link, physical);
      const body = await feedbackService.previewOnboardingReport(input);
      prepare({ input, body });
    } catch {
      notify('previewError');
    } finally {
      lock(false);
    }
  };
  const deliver = async (send: boolean) => {
    if (!prepared || !approved || busy) return;
    lock(true);
    notify('');
    try {
      if (send) {
        const result = await feedbackService.submitReport(prepared.input);
        if (!result.report_id) throw Error();
        onSent(result.report_id);
        discard('submitted');
      } else {
        await feedbackService.saveReport(prepared.input);
        notify('saved');
        approve(false);
      }
    } catch {
      notify(send ? 'sendError' : 'saveError');
      approve(false);
    } finally {
      lock(false);
    }
  };
  const p = r.latest;
  const label =
    r.driver.controller_driver ?? r.driver.controller_model ?? r.driver.controller_family;
  return (
    <section className={box} aria-label={t('firstUse.title')}>
      <strong>{t('firstUse.title')}</strong>
      <p role="status">
        {t('firstUse.summary', {
          driver: label ?? t('firstUse.unknown'),
          result: t('firstUse.' + r.outcome),
          seconds: (r.duration / 1000).toFixed(1),
        })}
      </p>
      {p && (
        <p>{t('firstUse.counts', { sent: p.sent, ack: p.acknowledged, retries: p.retries })}</p>
      )}
      {r.anomalies.length > 0 && <p>{t('firstUse.flags', { count: r.anomalies.length })}</p>}
      {reading ? (
        <p>{t('firstUse.reading')}</p>
      ) : !traffic?.sample.length ? (
        <p>{r.consoleSummary ? t('firstUse.restored') : t('firstUse.noConsole')}</p>
      ) : (
        <>
          <p>
            {t('firstUse.tail', {
              sent: traffic.sent,
              received: traffic.received,
              errors: traffic.errors,
            })}
          </p>
          <details>
            <summary>{t('firstUse.samples')}</summary>
            <pre className="max-h-40 overflow-auto text-hint">
              {JSON.stringify(traffic.sample, null, 2)}
            </pre>
            <label>
              <input
                type="checkbox"
                disabled={busy}
                checked={raw}
                onChange={(e) => {
                  include(e.target.checked);
                  reset();
                }}
              />{' '}
              {t('firstUse.include')}
            </label>
          </details>
        </>
      )}
      <label className="block">
        {t('firstUse.result')}
        <select
          className={field}
          value={observed}
          disabled={busy}
          onChange={(e) => {
            choose(e.target.value as Observation);
            reset();
          }}
        >
          {outcomes.map((k) => (
            <option key={k} value={k}>
              {t('firstUse.' + k)}
            </option>
          ))}
        </select>
      </label>
      <p>{t('firstUse.'+assessFirstUse(r,observed,physical).status)}</p>
      <details>
        <summary>{t('firstUse.physical')}</summary>
        <p>{t('firstUse.onlyObserved')}</p>
        {checks.map(k=><label className="block" key={k}>{t('firstUse.check_'+k)}
          <select className={field} disabled={busy} value={physical[k]??'unobserved'} onChange={ev=>{
            setPhysical({...physical,[k]:ev.target.value as PhysicalChecks[typeof k]});reset();
          }}>
            <option value="unobserved">{t('firstUse.unobserved')}</option>
            <option value="matched">{t('firstUse.matched')}</option>
            <option value="different">{t('firstUse.different')}</option>
          </select>
        </label>)}
      </details>
      <label className="block">
        {t('firstUse.notes')}
        <textarea
          className={field}
          maxLength={1200}
          value={notes}
          disabled={busy}
          onChange={(e) => {
            edit(e.target.value);
            reset();
          }}
        />
      </label>
      <label className="block">
        {t('firstUse.link')}
        <input
          className={field}
          value={link}
          disabled={busy}
          maxLength={100}
          onChange={(e) => {
            change(e.target.value);
            reset();
          }}
        />
      </label>
      {prior && !link && (
        <Button
          disabled={busy}
          onClick={() => {
            change(prior);
            reset();
          }}
        >
          {t('firstUse.prior', { id: prior })}
        </Button>
      )}
      <details>
        <summary>{t('firstUse.stage')}</summary>
        <ol className="list-inside list-decimal">
          {[
            !!link.trim(),
            true,
            (p?.acknowledged ?? 0) > 0,
            observed === 'matched' && r.outcome === 'completed',
            r.driver.product_tier === 'supported',
          ].map((v, i) => (
            <li key={i}>
              {t('firstUse.level' + i)} {t(v ? 'firstUse.yes' : 'firstUse.unknown')}
            </li>
          ))}
        </ol>
        <p>{t('firstUse.limit')}</p>
      </details>
      <p>{t('firstUse.privacy')}</p>
      {!prepared && (
        <Button disabled={!!reading || busy} onClick={() => void preview()}>
          {t('firstUse.preview')}
        </Button>
      )}
      {prepared && (
        <>
          <pre className="max-h-60 overflow-auto whitespace-pre-wrap break-all text-hint">
            {JSON.stringify(prepared.body, null, 2)}
          </pre>
          <label className="block">
            <input
              type="checkbox"
              checked={approved}
              disabled={busy}
              onChange={(e) => approve(e.target.checked)}
            />{' '}
            {t('firstUse.approve')}
          </label>
          <div className="flex flex-wrap gap-2">
            <Button disabled={!approved || busy} onClick={() => void deliver(false)}>
              {t('firstUse.save')}
            </Button>
            <Button disabled={!approved || busy} onClick={() => void deliver(true)}>
              {t('firstUse.send')}
            </Button>
          </div>
        </>
      )}
      {notice && <p role="status">{t('firstUse.' + notice)}</p>}
      <Button disabled={busy} onClick={() => discard()}>
        {t('firstUse.discard')}
      </Button>
    </section>
  );
}
