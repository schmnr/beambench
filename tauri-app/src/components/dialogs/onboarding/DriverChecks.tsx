import { addSamples, privateSettings, sampleFeature } from '../../../services/laserEvidenceDiscovery';
import { useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { compareBundle, plan, features, type Feature, type Outcome, type Supplement } from '../../../services/laserEvidenceAnalysis';
import { exportData, readRecording, maxBytes } from '../../../services/laserEvidenceFrames';
import type { Transport } from '../../../services/laserEvidence';
import { useOnboardingStore } from '../../../stores/onboardingStore';
import { useRemoteHostStore } from '../../../stores/remoteHostStore';
import { Button } from '../../shared/Button';

const input = 'w-full min-w-0 rounded-bb-control border border-bb-border bg-bb-bg px-2 py-1 text-label text-bb-text';
const options = ['unknown', 'documented', 'unavailable', 'missing', 'matches', 'different'] as const;

export function DriverChecks({ transport }: { transport: Transport }) {
  const { t } = useTranslation();
  const text = (key: string) => t('dialog.onboarding.evidence.' + key);
  const data = useOnboardingStore((s) => s.evidence);
  const dossier = useOnboardingStore((s) => s.dossier);
  const triage = useOnboardingStore((s) => s.triage);
  const busy = useOnboardingStore((s) => s.busy);
  const update = useOnboardingStore((s) => s.updateEvidence);
  const scan = useOnboardingStore((s) => s.readSettings);
  const remote = useRemoteHostStore((s) => s.enabled);
  const [feature, choose] = useState<Feature>('jobFormat');
  const [error, fail] = useState(false);
  const [reading, read] = useState(false);
  const report = useMemo(() => plan(data, dossier, triage, transport), [data, dossier, triage, transport]);
  const records = data.configuration ?? [];
  const active = report.featureReview.some((r) => r.feature === feature) ? feature : 'jobFormat';
  const supplements = data.supplements ?? [];
  const factory = triage?.diff.usb_devices.some((d) => d.vendor_id === 0x04b4 && d.product_id === 0x1004);
  const family = [...new Set([...report.families, ...report.configured, ...(report.matchedAdapter ? [report.matchedAdapter] : [])].map((s) => s.toUpperCase()))];
  const version = records.map((r) => r.fields.softwareVersionHint).find((v) => typeof v === 'string');
  const problem = records.some((r) => r.unresolved.length || r.warnings);
  const readFile = async (file: File, kind: 'compare' | Supplement['format']) => {
    const initial = useOnboardingStore.getState();
    const valid = () => {
      const now = useOnboardingStore.getState();
      return now.session === initial.session && now.evidence === data && now.dossier === dossier && now.step === 'dossier' && !now.busy;
    };
    fail(false);
    read(true);
    try {
      if (kind === 'compare') {
        if (file.size > 24 * 1024 * 1024) throw new Error();
        const baseline = compareBundle(await file.text(), data, transport, triage, dossier.brand_and_model);
        if (valid()) update({ baseline });
      } else {
        if (!file.size || file.size > maxBytes) throw new Error();
        const trace = kind === 'export' ? exportData(await file.arrayBuffer()) : await readRecording(file);
        const previous = data.unknown ? supplements : supplements.filter((s) => s.feature !== active || s.format !== kind);
        const used = previous.flatMap((s) => s.frames).reduce((sum, f) => sum + f.hex.length / 2, 0);
        if (!trace.frames || previous.length >= (data.unknown ? 16 : 8) || used + trace.bytes > maxBytes ||
          previous.reduce((sum, s) => sum + s.frames.length, 0) + trace.frames.length > 8192) throw new Error();
        if (valid()) update({ supplements: [...previous, { feature: active, frames: trace.frames, format: kind }] });
      }
    } catch { if (valid()) fail(true); }
    finally { read(false); }
  };
  const fileInput = (kind: 'compare' | Supplement['format']) => (
    <label className="block py-1">{t('dialog.onboarding.evidence.input_' + kind)}
      <input type="file" disabled={busy || reading} className="block max-w-full" onChange={(ev) => {
        const file = ev.target.files?.[0];
        ev.target.value = '';
        if (file) void readFile(file, kind);
      }} />
    </label>
  );
  const batch = async (files: File[]) => {
    const initial = useOnboardingStore.getState();
    read(true);
    fail(false);
    try {
      if (!files.length || files.length > 16 || files.reduce((n,f) => n + f.size,0) > maxBytes * 4) throw new Error('size');
      const items: Supplement[] = [];
      for (const f of files) {
        if (!f.size || f.size > maxBytes) throw new Error('size');
        const log = /\.(pcap|cap|csv|jsonl|log|txt)$/i.test(f.name);
        const trace = log ? await readRecording(f) : exportData(await f.arrayBuffer());
        items.push({ feature: sampleFeature(f.name), format: log ? 'log' : 'export', frames: trace.frames! });
      }
      const now = useOnboardingStore.getState();
      if (now.session === initial.session && now.evidence === data && now.step === 'dossier' && !now.busy)
        update({ supplements: addSamples(supplements,items) });
    } catch { fail(true); }
    finally { read(false); }
  };
  const logInput = fileInput('log');
  const exportInput = fileInput('export');
  const compareInput = fileInput('compare');
  return (
    <div data-evidence-checks className="space-y-2 border-t border-bb-border pt-3">
      {!remote && <>
        <strong>{t('dialog.onboarding.evidence.settingsTitle')}</strong>
        <p className="text-hint text-bb-text-muted">{data.unknown ? t('dialog.onboarding.evidence.unknownInfo') : t('dialog.onboarding.evidence.settingsInfo')}</p>
        {!records.length && <p>{t('dialog.onboarding.evidence.autoFolder')}</p>}
        {!records.length ? <Button disabled={busy} onClick={() => void scan(!!factory)}>
          {t('dialog.onboarding.evidence.pickSettings')}
        </Button> : <>
          <p role="status">{t('dialog.onboarding.evidence.foundSettings', { count: records.length, fields: report.settingsFields.join(', ') })}</p>
          {typeof version === 'string' && !data.software && <Button disabled={busy}
            onClick={() => update({ software: version })}>
            {t('dialog.onboarding.evidence.confirmVersion', { version })}
          </Button>}
          {data.unknown && records.map((r,i) => Array.isArray(r.fields.candidateGrids) && <p key={i}>
            {t('dialog.onboarding.evidence.grids',{ sizes:r.fields.candidateGrids.map((g) => [g.side,g.side].join(String.fromCharCode(215))).join(', ') })}
          </p>)}
          {problem && <p className="text-bb-warning-fg">{t('dialog.onboarding.evidence.partialSettings')}</p>}
          <details>
            <summary className="cursor-pointer">{t('dialog.onboarding.evidence.inspectSettings')}</summary>
            <pre className="max-h-44 overflow-auto text-hint">{JSON.stringify(privateSettings(records), null, 2)}</pre>
          </details>
          <Button disabled={busy} onClick={() => update({ configuration: undefined })}>{t('dialog.onboarding.evidence.removeConfig')}</Button>
        </>}
      </>}
      {!remote && data.unknown && <div className="space-y-2">
        <label className="block">{t('dialog.onboarding.evidence.batch')}
          <input type="file" multiple className="block max-w-full" disabled={busy || reading} onChange={(ev) => {
            const picked = Array.from(ev.target.files ?? []);
            ev.target.value = '';
            if (picked.length) void batch(picked);
          }} />
        </label>
        <p className="text-hint">{t('dialog.onboarding.evidence.batchHelp')}</p>
        {supplements.map((s,i) => <div key={i} className="flex flex-wrap items-center gap-2">
          <span>{t('dialog.onboarding.evidence.batchRow',{ index:i+1, count:s.frames.length, bytes:s.frames.reduce((n,f) => n+f.hex.length/2,0) })}</span>
          <select aria-label={t('dialog.onboarding.evidence.attachFor')} value={s.feature} disabled={busy || reading} onChange={(ev) =>
            update({ supplements: supplements.map((v,j) => j === i ? { ...v, feature: ev.target.value as Feature } : v) })}>
            {features.map((k) => <option key={k} value={k}>{t('dialog.onboarding.evidence.feature_' + k)}</option>)}
          </select>
          <Button disabled={busy || reading} onClick={() => update({ supplements: supplements.filter((_,j) => j !== i) })}>{t('dialog.onboarding.evidence.remove')}</Button>
        </div>)}
      </div>}
      <div className="space-y-1 rounded-bb-control bg-bb-bg p-3">
        <strong>{t('dialog.onboarding.evidence.analysis')}</strong>
        {data.unknown && report.traces.map((r) => r.repeatedTailPairs > 0 && <p key={r.action}>
          {t('dialog.onboarding.evidence.tailPairs',{ count:r.repeatedTailPairs,action:text(r.action) })}
        </p>)}
        {family.length > 0 && <p>{t('dialog.onboarding.evidence.possible', { family: family.join(', ') })}</p>}
        {report.traces.map((s) => <p key={s.action}>{t('dialog.onboarding.evidence.summary', {
          action: text(transport === 'file' ? 'export' : s.action), patterns: s.distinct, count: s.count, pairs: s.adjacentPairTypes,
        })}</p>)}
        {report.traces.some((s) => s.statusPairs > 0) && <p>{t('dialog.onboarding.evidence.pairs', {
          count: report.traces.reduce((n, s) => n + s.statusPairs, 0),
        })}</p>}
        {report.traces.map((s) => s.offlineCheck && <p key={s.action}>
          {t('dialog.onboarding.evidence.offlineResult', { action: text(s.action), count: s.offlineCheck.accepted, version: s.offlineCheck.version })}
        </p>)}
        {report.next.slice(0, 2).map((k) => <p key={k}>{t('dialog.onboarding.evidence.need_' + k)}</p>)}
        <p className="text-hint text-bb-text-muted">{t('dialog.onboarding.evidence.analysisLimit')}</p>
      </div>
      <details>
        <summary className="cursor-pointer">{t('dialog.onboarding.evidence.features')}</summary>
        <p className="my-2">{t('dialog.onboarding.evidence.featureInfo')}</p>
        {report.featureReview.map((r) => (
          <label className="my-2 block" key={r.feature}>{t('dialog.onboarding.evidence.need_' + r.feature)}
            {r.evidence && t('dialog.onboarding.evidence.evidenceFound')}
            <select className={input} disabled={busy} value={r.owner ?? options[0]} onChange={(ev) => {
              const result = ev.target.value;
              update({ outcomes: { ...data.outcomes, [r.feature]: result === options[0] ? undefined : result as Outcome } });
            }}>
              {options.map((k) => <option key={k} value={k}>{t('dialog.onboarding.evidence.outcome_' + k)}</option>)}
            </select>
          </label>
        ))}
        {!remote && !data.unknown && <>
          <label className="block">{t('dialog.onboarding.evidence.attachFor')}
            <select className={input} value={active} disabled={busy || reading}
              onChange={(ev) => choose(ev.target.value as Feature)}>
              {report.featureReview.map((r) => <option key={r.feature} value={r.feature}>{t('dialog.onboarding.evidence.feature_' + r.feature)}</option>)}
            </select>
          </label>
          <p className="text-hint">{t('dialog.onboarding.evidence.attachInfo')}</p>
          {logInput}
          {exportInput}
          {supplements.map((s, i) => <div key={i} className="flex items-center justify-between gap-1">
            {t('dialog.onboarding.evidence.extra', { feature: t('dialog.onboarding.evidence.feature_' + s.feature), type: s.format, count: s.frames.length })}
            <Button disabled={busy} onClick={() => update({ supplements: supplements.filter((_, n) => i !== n) })}>
              {t('dialog.onboarding.evidence.remove')}
            </Button>
          </div>)}
        </>}
      </details>
      {!remote && <details open={!!data.request}>
        <summary className="cursor-pointer">{t('dialog.onboarding.evidence.checkBuild')}</summary>
        <p>{t('dialog.onboarding.evidence.compareBundle')}</p>
        {compareInput}
        {data.baseline && <p role="status">{t('dialog.onboarding.evidence.result_' + data.baseline.baseline)}
          {t('dialog.onboarding.evidence.matchedCount', { count: data.baseline.matched, total: data.baseline.compared })}</p>}
      </details>}
      {error && <p role="alert">{t('dialog.onboarding.evidence.badSupplement')}</p>}
    </div>
  );
}
