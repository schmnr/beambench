import { useEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { useTranslation } from 'react-i18next';
import { ChevronDown, ChevronUp, Ruler, Save } from '../../icons';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import { machineService } from '../../services/machineService';
import { useMachineStore } from '../../stores/machineStore';
import type { HeightAction, HeightProgress } from '../../types/machine';
import { isMacPlatform, isWindowsPlatform } from '../../utils/platform';
import { Button } from '../shared/Button';
import { MovableResizableDialogFrame } from '../shared/MovableResizableDialogFrame';
import { Select } from '../shared/Select';
import { ToolButton } from '../shared/ToolButton';
import { withFocusCamera } from './bslUi';

type Props = { profileId: string; ready: boolean };
type Phase = 'prepare' | 'ruler' | 'restore' | 'done';

function refreshFocusCard() {
  useMachineStore.setState(s => ({ bslHeightRevision: s.bslHeightRevision + 1 }));
}

export function BslHeightWizard({ profileId, ready }: Props) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  if (!isMacPlatform() && !isWindowsPlatform()) return null;
  return <>
    <Button centered icon={<Ruler size={16} aria-hidden />} disabled={!ready} onClick={() => setOpen(true)}>
      {t('panels.machine.camera.height_wizard')}
    </Button>
    {open && <HeightDialog profileId={profileId} ready={ready} close={() => setOpen(false)} />}
  </>;
}

function HeightDialog({ profileId, ready, close }: Props & { close(): void }) {
  const { t, i18n } = useTranslation();
  const [phase, setPhase] = useState<Phase>('prepare');
  const [local, setLocal] = useState<boolean>();
  const [busy, setBusy] = useState<HeightAction['kind'] | 'jog'>();
  const [progress, setProgress] = useState<HeightProgress>();
  const [draft, setDraft] = useState('');
  const [step, setStep] = useState(10);
  const [error, setError] = useState('');
  const [summary, setSummary] = useState('');
  const running = useRef(false);
  const stop = useMachineStore(s => s.emergencyStop);
  const title = t('panels.machine.camera.height_wizard');
  const mm = (distance: number) => distance.toLocaleString(i18n.language, { maximumFractionDigits: 2 });

  useEffect(() => {
    let current = true;
    void machineService.bslHeightAction(profileId, { kind: 'status' }).then(status => {
      if (current && status.kind === 'status') setLocal(status.local);
    }, e => {
      if (current) setError(localizeBackendMessage(backendErrorMessage(e)));
    });
    return () => {
      current = false;
      if (running.current) void useMachineStore.getState().emergencyStop();
    };
  }, [profileId]);

  async function perform(action: HeightAction | { kind: 'jog'; up: boolean }) {
    if (!ready || running.current) return;
    running.current = true;
    setError('');
    setBusy(action.kind);
    setProgress(undefined);
    try {
      if (action.kind === 'jog') {
        await machineService.stepBslLift(action.up, step);
        return;
      }
      const run = () => machineService.bslHeightAction(profileId, action, setProgress);
      const result = await (action.kind === 'restore' ? run() : withFocusCamera(run));
      if (result.kind === 'scanned') {
        setDraft(result.draft);
        setPhase('ruler');
      } else if (result.kind === 'saved' || result.kind === 'restored') {
        setSummary(result.kind === 'saved'
          ? t('panels.machine.camera.height_reading', { height: mm(result.height_mm) })
          : t('panels.machine.camera.height_restored'));
        setPhase('done');
      }
    } catch (e) {
      setError(localizeBackendMessage(backendErrorMessage(e)));
    } finally {
      running.current = false;
      setBusy(undefined);
      refreshFocusCard();
    }
  }

  const interrupt = () => {
    if (phase === 'ruler') {
      setDraft('');
      setPhase('prepare');
    }
    void stop();
  };
  const scan = () => void perform({ kind: 'scan' });
  const save = () => void perform({ kind: 'save', draft });
  const restore = () => void perform({ kind: 'restore' });
  const raiseLift = () => void perform({ kind: 'jog', up: true });
  const lowerLift = () => void perform({ kind: 'jog', up: false });
  const askRestore = () => setPhase('restore');

  return createPortal(
    <MovableResizableDialogFrame
      agentControls={{ state: { phase, busy, progress, step, error, summary } }} title={title} titleId="height-title" testId="height-wizard"
      initialWidth={468} initialHeight={384} minHeight={236} minWidth={340} fitContent
      onRequestClose={() => { if (!running.current) close(); }} closeDisabled={!!busy}
      footer={<div className="flex flex-wrap items-center justify-end gap-2 p-3">
        {busy ? <Button tone="danger" onClick={interrupt}>{t('panels.machine.laser.stop')}</Button> : <>
          <Button onClick={close}>{t(phase === 'done' ? 'common.close' : 'common.cancel')}</Button>
          {phase === 'prepare' && <Button disabled={!ready || local == null} tone="primary"
            onClick={scan}>{t('panels.machine.camera.height_scan')}</Button>}
          {phase === 'ruler' && <Button disabled={!ready} tone="primary" icon={<Save size={16} aria-hidden />}
            onClick={save}>{t('panels.machine.camera.focus_save')}</Button>}
          {phase === 'restore' && <Button tone="caution" disabled={!ready}
            onClick={restore}>{t('panels.machine.camera.height_restore')}</Button>}
        </>}
      </div>}>
      <div className="space-y-3 overflow-y-auto p-4 text-label text-bb-text">
        {busy === 'scan' ? <div className="space-y-2" role="status">
          <div className="flex items-center justify-between gap-2 tabular-nums">
            {progress?.total ? title : t('panels.machine.camera.height_home')}
            {!!progress?.total && <span>{progress.completed} / {progress.total}</span>}
          </div>
          <progress className="w-full" aria-label={title} value={progress?.total ? progress.completed : undefined}
            max={progress?.total || 1} />
        </div> : phase === 'prepare' ? <>
          <p>{t('panels.machine.camera.height_prepare')}</p>
          {local && <Button tone="quiet" onClick={askRestore}>
            {t('panels.machine.camera.height_restore')}
          </Button>}
        </> : phase === 'ruler' ? <>
          <p>{t('panels.machine.camera.height_ruler')}</p>
          <div className="flex items-center justify-center gap-1.5">
            <Select hideLabel label={t('panels.machine.jog.step_size_mm')} value={String(step)}
              disabled={!ready || !!busy} onChange={v => setStep(Number(v))}
              options={[0.1, 0.5, 1, 2, 5, 10].map(v => ({ value: String(v), label: `${mm(v)} mm` }))} />
            <ToolButton label={t('dialog.device_settings.bsl_lift_up')} icon={<ChevronUp size={16} />}
              disabled={!ready || !!busy} onClick={raiseLift} />
            <ToolButton label={t('dialog.device_settings.bsl_lift_down')} icon={<ChevronDown size={16} />}
              disabled={!ready || !!busy} onClick={lowerLift} />
          </div>
        </> : phase === 'restore' ? <p>{t('panels.machine.camera.height_reset_prompt')}</p>
          : <p role="status">{summary}</p>}
        {error && <p role="alert" className="text-bb-warning-fg">{error}</p>}
      </div>
    </MovableResizableDialogFrame>, document.body);
}
