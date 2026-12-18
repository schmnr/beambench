import { discoveryLines } from '../../../services/laserEvidenceDashboard';
import { emissionLines } from '../../../services/laserEvidenceEmission';
import { binaries } from '../../../services/laserEvidenceDiscovery';
import { useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { onboardingService } from '../../../services/onboardingService';
import { invoke } from '../../../services/invoke';
import { driverBundle } from '../../../services/laserEvidenceFrames';
import { ownerSpecs, type Action } from '../../../services/laserEvidence';
import { useOnboardingStore } from '../../../stores/onboardingStore';
import { Button } from '../../shared/Button';

const actions: Action[] = ['idle', 'connect'];

export function useDriverBundle(disabled: boolean) {
  const advanced = useOnboardingStore((s) => s.advancedCapture);
  const { t } = useTranslation();
  const evidence = useOnboardingStore((s) => s.evidence);
  const dossier = useOnboardingStore((s) => s.dossier);
  const triage = useOnboardingStore((s) => s.triage);
  const network = useOnboardingStore((s) => s.networkOnly);
  const [include, setInclude] = useState(actions);
  const [approved, approve] = useState(false);
  const [saving, setSaving] = useState(false);
  const [saved, setSaved] = useState(false);
  const [preview, show] = useState(false);
  const [consents, allow] = useState<string[]>([]);
  const binaryFiles = binaries(evidence.configuration).filter((v,i,a) => v.privateBase64 && a.findIndex((x) => x.sha256 === v.sha256) === i);
  const [approvedProjects, approveProjects] = useState<string[]>([]);
  const [withSessions, selectSessions] = useState(true);
  const [withProjects, selectProjects] = useState(false);
  const sessions = evidence.sessions?.length ?? 0;
  const projects = useMemo(() => evidence.projects ?? [], [evidence.projects]);
  const [config, setConfig] = useState(true);
  const [includeTrials, setTrials] = useState(true);
  const hasTrials = !!evidence.trials?.length;
  const [samples, setSamples] = useState(true);
  const [remember, setRemember] = useState(dossier.willing_to_test);
  const [notice, setNotice] = useState('');
  const available = actions.filter((a) => evidence[a]?.trace.frames?.length);
  const settings = !!evidence.configuration?.length;
  const extra = !!evidence.supplements?.length;
  const hasSpecs = !!ownerSpecs(evidence.ownerSpecs);
  const [includeSpecs, setIncludeSpecs] = useState(true);
  const availableData = !!(hasSpecs || sessions || projects.length || hasTrials || available.length || settings || extra || evidence.validation || evidence.outcomes);
  const selected = (hasSpecs && includeSpecs) || (withSessions && sessions>0) || (withProjects && !!projects.length) || (includeTrials && hasTrials) || (settings && config) || (extra && samples) || available.some((a) => include.includes(a))
    || !!evidence.validation || !!evidence.outcomes;
  const reset = () => { approve(false); setSaved(false); setNotice(''); };
  const bundle = useMemo(() => !availableData ? null : driverBundle({ ...evidence,
    ownerSpecs: includeSpecs ? evidence.ownerSpecs : undefined,
    idle: include.includes('idle') ? evidence.idle : undefined,
    connect: include.includes('connect') ? evidence.connect : undefined,
    trials: includeTrials ? evidence.trials : undefined, configuration: config ? evidence.configuration : undefined,
    sessions: withSessions ? evidence.sessions : undefined, projects: withProjects ? projects : undefined,
    supplements: samples ? evidence.supplements : undefined }, dossier, triage, network, include, config ? consents : [], withProjects ? approvedProjects : []),
    [availableData, evidence, includeTrials, config, withSessions, withProjects, projects, samples, dossier, triage, network, include, consents, approvedProjects, includeSpecs]);
  if (!bundle) return { controls: null, selected: null, withSessions: false, saving: false, include };

  const save = async () => {
    if (!selected || !approved || saving || disabled) return;
    setSaving(true);
    setSaved(false);
    setNotice('');
    const store = useOnboardingStore.getState();
    store.setError(null);
    try {
      const success = await invoke<boolean>('onboarding_save_payload', { trace: bundle });
      setSaved(success);
      if (success && remember && triage?.fingerprint) {
        try {
          await onboardingService.rememberLaser(triage.fingerprint, dossier, false);
          setNotice(t('dialog.onboarding.evidence.savedRemember'));
        } catch { setNotice(t('dialog.onboarding.evidence.savedRememberFailed')); }
      }
    } catch (err) { store.setError(String(err)); }
    finally { setSaving(false); }
  };
  const study = bundle.development;
  const includeConnection = include.includes('connect');
  const controls = (
    <fieldset disabled={disabled || saving} className="min-w-0 space-y-2 rounded-bb-control border border-bb-border p-3 text-label text-bb-text">
      <strong>{t('dialog.onboarding.evidence.bundle')}</strong>
      <p>{t('dialog.onboarding.evidence.bundleInfo')}</p>
      {hasSpecs && <label className="block">
        <input type="checkbox" checked={includeSpecs}
          onChange={ev => { setIncludeSpecs(ev.target.checked); reset(); }} />
        {t('dialog.onboarding.evidence.ownerSpecs')}
      </label>}
      {available.map((action) => {
        const trace = evidence[action]!.trace;
        return <label className="block" key={action}>
          <input type="checkbox" checked={include.includes(action)} disabled={saving} onChange={(ev) => {
            setInclude(ev.target.checked ? [...include, action] : include.filter((a) => a !== action));
            reset();
          }} />
          {t('dialog.onboarding.evidence.bundleRow', { action: t('dialog.onboarding.evidence.' +
            (evidence.transport === 'file' ? 'export' : action)), incoming: trace.inbound, outgoing: trace.count - trace.inbound, bytes: trace.bytes })}
          {evidence.transport !== 'file' && (!trace.inbound || trace.count === trace.inbound) && t('dialog.onboarding.evidence.oneWay')}
        </label>;
      })}
      {includeConnection && evidence.connect?.trace.markers && <p>
        {t('dialog.onboarding.evidence.actionsPrivate',{count:evidence.connect.trace.markers.length,extra:evidence.connect.trace.repeat?.count??0})}
      </p>}
      {hasTrials && <label className="block"><input type="checkbox" disabled={saving} checked={includeTrials}
        onChange={(ev) => { setTrials(ev.target.checked); reset(); }} />{t('dialog.onboarding.evidence.includeTrials')}</label>}
      {hasTrials && [...new Set(evidence.trials?.map((v) => v.task))].map((task) => <p key={task}>
        {t('dialog.onboarding.evidence.trialOverview', { task: t('dialog.onboarding.evidence.task_' + task),
          count: evidence.trials?.filter((v) => v.task === task).length })}
      </p>)}
      {!!sessions && <label className="block"><input type="checkbox" checked={withSessions} disabled={saving}
        onChange={ev=>{selectSessions(ev.target.checked);reset();}} />{t('dialog.onboarding.evidence.shareSessions',{count:sessions})}</label>}
      {!!projects.length && <label className="block"><input type="checkbox" checked={withProjects} disabled={saving}
        onChange={ev=>{selectProjects(ev.target.checked);reset();}} />{t('dialog.onboarding.evidence.shareProjects')}</label>}
      {withProjects && projects.map((p,i)=><label key={p.sha256} className="block">
        <input type="checkbox" checked={approvedProjects.includes(p.sha256)} disabled={saving}
          onChange={ev=>{approveProjects(ev.target.checked?[...approvedProjects,p.sha256]:approvedProjects.filter(x=>x!==p.sha256));reset();}} />
        {t('dialog.onboarding.evidence.shareProject',{n:i+1,bytes:p.bytes,id:p.sha256.slice(0,10)})}</label>)}
      {settings && <label className="block"><input type="checkbox" disabled={saving} checked={config}
        onChange={(ev) => { setConfig(ev.target.checked); reset(); }} />{t('dialog.onboarding.evidence.includeSettings')}</label>}
      {config && !!binaryFiles.length && <div className="space-y-1">
        <p className="text-bb-warning-fg">{t('dialog.onboarding.evidence.privateWarning')}</p>
        {binaryFiles.map((f) => <label className="block" key={f.sha256}>
          <input type="checkbox" disabled={saving} checked={consents.includes(f.sha256)}
            onChange={(ev) => { allow(ev.target.checked ? [...consents,f.sha256] : consents.filter((h) => h !== f.sha256)); reset(); }} />
          {t('dialog.onboarding.evidence.privateItem', { format: f.format, bytes: f.bytes, id: f.sha256.slice(0,10) })}
        </label>)}
      </div>}
      {extra && <label className="block"><input type="checkbox" disabled={saving} checked={samples}
        onChange={(ev) => { setSamples(ev.target.checked); reset(); }} />{t('dialog.onboarding.evidence.includeSamples')}</label>}
      {advanced && triage?.fingerprint && <label className="block"><input type="checkbox" disabled={saving} checked={remember}
        onChange={(ev) => { setRemember(ev.target.checked); reset(); }} />{t('dialog.onboarding.evidence.offerNotice')}</label>}
      {advanced && <>
      {selected && <details className="space-y-2">
        <summary>{t('dialog.onboarding.evidence.dashboardTitle')}</summary>
        <div className="grid gap-2 sm:grid-cols-2">
          {study.discovery.cards.map(c=><div key={c.name} className="rounded-bb-control border border-bb-border p-2">
            <strong>{c.name} · {c.state}</strong><p>{c.value}</p>
          </div>)}
        </div>
        <strong>{t('dialog.onboarding.evidence.dashboardNext')}</strong>
        <ol className="list-decimal pl-5">{study.discovery.next.map((n,i)=><li key={i}>{n.task}</li>)}</ol>
        {discoveryLines(study.discovery).slice(0,24).map((v,i)=><p key={i}>{v}</p>)}
        <p>{t('dialog.onboarding.evidence.dashboardExport')}</p>
      </details>}
      {(config || withSessions || samples || include.length>0) && <details>
        <summary>{t('dialog.onboarding.evidence.emissionTitle')}</summary>
        <p>{t('dialog.onboarding.evidence.emissionInfo')}</p>
        {emissionLines(study.emission).map((line,i)=><p key={i}>{line}</p>)}
      </details>}
      <details>
        <summary>{t('dialog.onboarding.evidence.offlineTitle')}</summary>
        <p>{t('dialog.onboarding.evidence.offlineInfo')}</p>
        {study.quality.map((q,i)=><p key={i}>{t('dialog.onboarding.evidence.qualityRow',{n:i+1,out:q.out,incoming:q.incoming,pairs:q.pairs,left:q.unpaired})}
          {q.duplicateOf>=0 && t('dialog.onboarding.evidence.duplicateCapture')}
          {(!q.incoming || !q.out) && t('dialog.onboarding.evidence.noDuplex')}</p>)}
        {study.stateStudy.map(x=>(x.duplicateOf < 0) && (x.streams.length>0 || x.layouts.length>0 || x.series.some(s=>s.transitions>0)) &&
          <p key={x.capture}>{t('dialog.onboarding.evidence.recordAnalysis',{n:x.capture+1,
            transitions:x.series.reduce((n,s)=>n+s.transitions,0),records:(x.streams.length?x.streams:x.layouts).reduce((n,l)=>n+l.total,0)})}</p>)}
        {study.fixtures && <p>{t('dialog.onboarding.evidence.fixtureCount',{n:study.fixtures.length,i:study.training+1})}</p>}
        {study.tests?.map(r=>!r.duplicate && <p key={r.capture}>{t('dialog.onboarding.evidence.prediction',{
          n:r.capture+1,exact:r.exact,total:r.pairs,known:r.recognized,ambiguous:r.uncertain,sequenceHits:r.contextExact,unpaired:r.unpaired})}</p>)}
      </details>
      </>}
      <div>
        <p>{t('dialog.onboarding.evidence.scanWarning',{count:study.privateFiles})}</p>
        {study.risks.map(r=><p className="text-bb-warning-fg" key={r}>{t('dialog.onboarding.evidence.risk_'+r)}</p>)}
      </div>
      <details onToggle={(ev) => show(ev.currentTarget.open)}>
        <summary className="cursor-pointer">{t('dialog.onboarding.evidence.inspect')}</summary>
        {preview && <pre className="max-h-60 overflow-auto bg-bb-bg p-2 font-mono text-hint">{JSON.stringify(bundle, null, 2)}</pre>}
      </details>
      {advanced && <>
      <label className="block">
        <input type="checkbox" checked={approved} disabled={saving} onChange={(ev) => approve(ev.target.checked)} />
        {available.length ? t('dialog.onboarding.evidence.permission') : t('dialog.onboarding.evidence.evidenceSaved')}
      </label>
      <Button tone="default" busy={saving} disabled={disabled || !approved || !selected}
        onClick={() => void save()}>{t('dialog.onboarding.evidence.saveBundle')}</Button>
      {notice && <p role="status">{notice}</p>}
      {saved && <p role="status">{t('dialog.onboarding.evidence.savedBundle')}</p>}
      </>}
    </fieldset>
  );
  return { controls, selected: selected ? bundle : null, withSessions, saving, include };
}
