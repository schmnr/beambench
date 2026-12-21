import { TextInput } from '../shared/TextInput';
import { Select } from '../shared/Select';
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
import { useUiStore } from '../../stores/uiStore';
import { useMachineStore } from '../../stores/machineStore';
import { ArrowUpRight } from '../../icons';
import { Button } from '../shared/Button';
import type { FeedbackReportInput } from '../../types/feedback';

const field = 'w-full min-w-0 rounded-bb-control bg-bb-bg px-2 py-1 text-label';
const box = 'space-y-2 rounded-bb-control border border-bb-border p-2 text-label text-bb-text';
const physicalOptions = ['unobserved', 'matched', 'different'] as const;
const outcomes: Observation[] = ['unobserved', 'matched', 'different', 'noOutput'];

// A one-time route for experimental drivers. Recording still requires a
// separate opt-in in Diagnostics and a review before anything is sent.
export function ExperimentalDriverLink({ onOpen }: { onOpen(): void }) {
  const { t } = useTranslation();
  const { armed, current, review } = useFirstUse();
  const runtime = useMachineStore(s => s.firstUseRuntime);
  const profile = useMachineStore(s => s.profiles.find(p => p.id === s.activeProfileId));
  const idle = useMachineStore(s => s.sessionState === 'ready' && !s.connectionPreview && !s.activeJobPurpose);
  if (!idle || !profile || profile.cnc_machine || runtime?.product_tier !== 'experimental' ||
      armed || current || review) return null;
  const id = identity(profile.id, runtime, profile.preset_id, profile.preset_version);
  if (alreadyOffered(id)) return null;
  return <div className="flex flex-wrap items-center justify-center gap-2">
    <Button wrap icon={<ArrowUpRight size={14} aria-hidden />} onClick={onOpen}>{t('firstUse.again')}</Button>
    <Button wrap tone="quiet" onClick={() => decline(id)}>{t('firstUse.skip')}</Button>
  </div>;
}

// Offer recording in Diagnostics. Keep opted-in recording and review visible in Run
// even when the user closes Diagnostics to start their job.
export function FirstUsePanel({ diagnostics = false }: { diagnostics?: boolean }) {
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
  if (!diagnostics && !armed && !current && !review && !receipt) return null;
  if (diagnostics && (armed || current || review)) {
    const showLaser = () => {
      const ui = useUiStore.getState();
      if (ui.workspaceMode !== 'run') ui.setWorkspaceMode('run');
      useUiStore.getState().showPanel('laser');
    };
    // Keep a single set of recording controls, even when both panels are open.
    return <Button centered wrap icon={<ArrowUpRight size={14} aria-hidden />} onClick={showLaser}>
      {review ? t('firstUse.ready') : [t('firstUse.again'), t('panels.registry.laser')].join(' · ')}
    </Button>;
  }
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
        <Button centered wrap onClick={() => show('')}>{t('firstUse.close')}</Button>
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
        <Button centered wrap onClick={() => arm()}>{t('firstUse.cancel')}</Button>
      </div>
    );
  if (again !== revision && (alreadyOffered(id) || runtime.product_tier === 'supported')) {
    return <Button centered wrap onClick={() => repeat(revision)}>{t('firstUse.again')}</Button>;
  }
  return (
    <div className={box}>
      <strong>{t('firstUse.offer')}</strong>
      <p>{t('firstUse.info')}</p>
      <div className="flex flex-wrap justify-center gap-2">
        <Button wrap
          onClick={() => {
            repeat(-1);
            arm(id);
          }}
        >
          {t('firstUse.optIn')}
        </Button>
        {runtime.product_tier==='experimental'&&<Button wrap onClick={()=>{repeat(-1);arm(id,true);}}>
          {t('firstUse.series')}
        </Button>}
        <Button wrap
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
              <input type="checkbox"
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
      <Select label={t('firstUse.result')} options={outcomes.map(k=>({value:k,label:t('firstUse.'+k)}))} value={observed}
          disabled={busy}
          onChange={(e) => {
            choose(e as Observation);
            reset();
          }} />
      <p>{t('firstUse.'+assessFirstUse(r,observed,physical).status)}</p>
      <details>
        <summary>{t('firstUse.physical')}</summary>
        <p>{t('firstUse.onlyObserved')}</p>
        {checks.map(k=><Select key={k} label={t('firstUse.check_'+k)} options={physicalOptions.map(v=>({value:v,label:t('firstUse.'+v)}))} disabled={busy} value={physical[k]??'unobserved'} onChange={ev=>{
            setPhysical({...physical,[k]:ev as PhysicalChecks[typeof k]});reset();
          }} />)}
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
      <TextInput stacked label={t('firstUse.link')} value={link} disabled={busy} maxLength={100}
        onChange={value=>{change(value);reset();}}/>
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
        <Button centered wrap disabled={!!reading || busy} onClick={() => void preview()}>
          {t('firstUse.preview')}
        </Button>
      )}
      {prepared && (
        <>
          <pre className="max-h-60 overflow-auto whitespace-pre-wrap break-all text-hint">
            {JSON.stringify(prepared.body, null, 2)}
          </pre>
          <label className="block">
            <input type="checkbox"
              checked={approved}
              disabled={busy}
              onChange={(e) => approve(e.target.checked)}
            />{' '}
            {t('firstUse.approve')}
          </label>
          <div className="flex flex-wrap justify-center gap-2">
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
      <Button centered wrap disabled={busy} onClick={() => discard()}>
        {t('firstUse.discard')}
      </Button>
    </section>
  );
}
