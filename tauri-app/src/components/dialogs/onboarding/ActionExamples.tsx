import { useMemo, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { addTrial, suggestTrial, reuseControls, contrast, geometry, isControl, limit, phases, tasks, type Task, type Phase } from '../../../services/laserEvidenceTrials';
import { exportData, readRecording } from '../../../services/laserEvidenceFrames';
import { useOnboardingStore } from '../../../stores/onboardingStore';
import { Button } from '../../shared/Button';

export function ActionExamples({ usb }: { usb: boolean }) {
  const { t } = useTranslation();
  const e = useOnboardingStore((s) => s.evidence);
  const update = useOnboardingStore((s) => s.updateEvidence);
  const capture = useOnboardingStore((s) => s.captureEvidence);
  const busy = useOnboardingStore((s) => s.busy);
  const [task, choose] = useState<Task>(usb ? 'refresh' : 'width');
  const [error, fail] = useState(false);
  const [reading, read] = useState(false);
  const [recording, record] = useState(false);
  const trials = e.trials ?? [];
  const result = useMemo(() => contrast(e.trials ?? [], task, geometry(task) ? [] :
    [...(e.idle?.trace.frames ?? []), ...(e.connect?.trace.frames ?? [])]), [e, task]);
  const source = trials.find((x) => x.task === task)?.source;
  const next = result.missing[0];
  const importExample = async (file: File, phase: Phase) => {
    const initial = useOnboardingStore.getState();
    read(true);
    fail(false);
    try {
      if (!file.size || file.size > limit) throw new Error();
      const binary = geometry(task);
      const data = binary ? exportData(await file.arrayBuffer()) : await readRecording(file);
      const now = useOnboardingStore.getState();
      if (now.session !== initial.session || now.step !== 'dossier' || now.busy || now.evidence !== e) return;
      update({ trials: addTrial(trials, { task, phase, source: binary ? 'export' : 'log', markers:data.markers, markersLimited:data.markersLimited, frames: data.frames! }) });
    } catch { fail(true); }
    finally { read(false); }
  };
  const live = async (phase: Phase, match = false) => {
    record(true);
    fail(false);
    try { await capture('idle', { mode: 'rawUsb', trial: phase, correlate: match ? 'first' : undefined }); }
    finally { record(false); }
  };
  const stable = result.offsets.reduce((sum, o) => sum + o.stable, 0);
  const variable = result.offsets.reduce((sum, o) => sum + o.variable, 0);
  const [skipped, skip] = useState<Task[]>([]);
  const suggested = suggestTrial(trials, usb, skipped);
  const canReuse = geometry(task) && !trials.some((x) => x.task === task)
    && trials.filter((x) => x.source === 'export' && geometry(x.task) && isControl(x.phase)).length === 2;
  const saved = [...new Set(trials.map((v) => v.task))];
  const locked = busy || reading || recording;
  return (
    <details className="rounded-bb-control border border-bb-border p-3">
      <summary className="cursor-pointer font-semibold">{t('dialog.onboarding.evidence.seriesTitle', { count: trials.length })}</summary>
      <p className="my-2">{t('dialog.onboarding.evidence.seriesInfo')}</p>
      {suggested ? <div className="mb-2 flex flex-wrap items-center gap-2">
        <strong>{t('dialog.onboarding.evidence.suggest', { task: t('dialog.onboarding.evidence.task_' + suggested) })}</strong>
        {suggested !== task && <Button disabled={locked} onClick={() => { choose(suggested); fail(false); }}>
          {t('dialog.onboarding.evidence.follow')}
        </Button>}
        <Button disabled={locked} onClick={() => {
          const ignored = [...skipped, suggested];
          skip(ignored);
          const following = suggestTrial(trials, usb, ignored);
          if (following) choose(following);
          fail(false);
        }}>{t('dialog.onboarding.evidence.skipSuggestion')}</Button>
      </div> : <p>{t('dialog.onboarding.evidence.reviewNow')}</p>}
      <select aria-label={t('dialog.onboarding.evidence.studyType')} className="w-full rounded-bb-control bg-bb-bg p-2"
        disabled={locked} value={task} onChange={(ev) => { choose(ev.target.value as Task); fail(false); }}>
        {tasks.map((k) => <option value={k} key={k}>{t('dialog.onboarding.evidence.task_' + k)}
          {saved.includes(k) && t('dialog.onboarding.evidence.attached')}</option>)}
      </select>
      <p className="my-2 text-bb-warning-fg">{t('dialog.onboarding.evidence.' +
        (geometry(task) ? 'offlineOnly' : task === 'refresh' ? 'refreshOnly' : 'existingOnly'))}</p>
      <p>{t('dialog.onboarding.evidence.guideTask_' + task)}</p>
      {canReuse && <Button disabled={locked} onClick={() => {
        try { update({ trials: reuseControls(trials, task) }); fail(false); }
        catch { fail(true); }
      }}>{t('dialog.onboarding.evidence.reuseA')}</Button>}
      {phases.map((phase, i) => {
        const item = trials.find((v) => v.task === task && v.phase === phase);
        const instruction = t('dialog.onboarding.evidence.' + (isControl(phase) ? 'control_' : 'change_') + task);
        return <div key={phase} className="mt-2 space-y-1 rounded-bb-control bg-bb-bg p-2">
          <b>{t('dialog.onboarding.evidence.seriesStep', { n: i + 1, instruction })}</b>
          {item ? <div className="flex flex-wrap items-center justify-between">
            <span>{t('dialog.onboarding.evidence.recordedTrial', { count: item.frames.length, bytes: result.sizes[i] })}</span>
            <Button disabled={locked} onClick={() => update({ trials: trials.filter((v) => v !== item) })}>
              {t('dialog.onboarding.evidence.remove')}
            </Button>
          </div> : phase === next && <>
            {task === 'refresh' && usb && source !== 'log' &&
              <>
                <Button disabled={locked} onClick={() => void live(phase)}>{t('dialog.onboarding.evidence.liveExample')}</Button>
                <Button disabled={locked} onClick={() => void live(phase,true)}>{t('dialog.onboarding.evidence.matchExample')}</Button>
              </>}
            {source !== 'usb' && <label className="block">
              {t('dialog.onboarding.evidence.' + (geometry(task) ? 'selectExport' : 'selectLog'))}
              <input className="block max-w-full" type="file" disabled={locked}
                onChange={(ev) => { const f = ev.target.files?.[0]; ev.target.value = ''; if (f) void importExample(f, phase); }} />
            </label>}
          </>}
        </div>;
      })}
      {recording && <p role="status">{t('dialog.onboarding.evidence.running')}</p>}
      {result.timelines?.map(row => <p key={row.phase}>{t('dialog.onboarding.evidence.exampleSummary',
        { phase: row.phase.toUpperCase(), count: row.rows.length + row.again.length, repeated: row.repeated })}</p>)}
      {error && <p role="alert">{t('dialog.onboarding.evidence.badTrial')}</p>}
      {result.complete && <div role="status" className="mt-2 space-y-1">
        <strong>{t('dialog.onboarding.evidence.repeatResult', { count: result.repeatedPatterns ?? 0, total: result.newPatterns ?? 0 })}</strong>
        {result.outsideBackground !== null && <p>{t('dialog.onboarding.evidence.outsideBackground', { count: result.outsideBackground })}</p>}
        {result.comparable && <p>{t('dialog.onboarding.evidence.stableResult', { stable, variable, ambiguous: result.ambiguous })}</p>}
        {!result.comparable && <p>{t('dialog.onboarding.evidence.differentSizes')}</p>}
        <p>{t('dialog.onboarding.evidence.correlation')}</p>
      </div>}
    </details>
  );
}
