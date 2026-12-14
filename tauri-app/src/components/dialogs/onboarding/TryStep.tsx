import { useEffect, useState, useSyncExternalStore } from 'react';
import { useTranslation } from 'react-i18next';
import {
  createOnboardingSimulation, simulationController,
  type SimulationController, type SimulationState,
} from '../../../services/onboardingSimulation';
import { useOnboardingStore } from '../../../stores/onboardingStore';
import { Button } from '../../shared/Button';
import { Select } from '../../shared/Select';

const controllers: SimulationController[] = ['grbl', 'marlin', 'smoothieware'];

const question = {
  read_status: 'moved', stop: 'idle', wait_job: 'moved', beam_off_job: 'square', low_power_mark: 'mark',
} as const;

function Trace({ state }: { state: SimulationState }) {
  const [x, y] = state.position;
  const mark = state.step === 'low_power_mark';
  const beam = state.phase === 'running' && state.strokes[state.strokes.length - 1]?.beam;
  return (
    <svg className="w-36 shrink-0 text-bb-text-muted" viewBox="-4 -4 28 28" aria-hidden="true">
      <g transform="translate(0 20) scale(1 -1)">
        {[0, 5, 10, 15, 20].map((p) => (
          <path key={p} d={`M0 ${p}h20 M${p} 0v20`} stroke="currentColor" opacity=".24" strokeWidth=".13" />
        ))}
        {state.strokes.map(({ from, to, beam }, i) => (
          (!mark || beam) && <line key={i} x1={from[0]} y1={from[1]} x2={to[0]} y2={to[1]}
            className={beam ? 'text-bb-warning-fg' : 'text-bb-accent'}
            stroke="currentColor" strokeWidth=".52" strokeLinecap="round" />
        ))}
        <circle cx={x} cy={y} r=".85" fill="currentColor" className={beam ? 'text-bb-warning-fg' : 'text-bb-text'} />
      </g>
    </svg>
  );
}

function Practice({ controller, onBack, onRetry }: {
  controller: SimulationController;
  onBack: () => void;
  onRetry: () => void;
}) {
  const { t } = useTranslation();
  const [runner] = useState(() => createOnboardingSimulation(controller));
  const state = useSyncExternalStore(runner.subscribe, runner.getSnapshot);
  useEffect(() => runner.stop, [runner]);
  const { phase, step, results } = state;
  const terminal = phase === 'failed' || phase === 'stopped' || phase === 'complete';
  const stepTitle = step === 'stop' ? t('dialog.quality_test.stop') : t(`dialog.onboarding.${step}`);
  const number = results.length + (terminal ? 0 : 1);
  const status = state.status === 'Idle' ? t('panels.machine.status.run_state.idle')
    : state.status === 'Running' ? t('panels.machine.status.run_state.run') : t('dialog.quality_test.stop');
  const position = `X${state.position[0]} Y${state.position[1]}`;
  const latest = state.transcript.filter((line) => line.step === step).slice(-3);
  return (
    <>
      <div className="overflow-hidden rounded-bb-control border border-bb-border bg-bb-bg">
        <div className="flex items-center gap-3 border-b border-bb-border px-3 py-2 text-label text-bb-text">
          <span className="shrink-0 font-mono text-hint text-bb-text-muted">{number} / {Object.keys(question).length}</span>
          <strong aria-live="polite">{stepTitle}</strong>
        </div>
        <div className="flex flex-wrap items-center justify-center gap-3 p-2">
          <Trace state={state} />
          <div className="min-w-0 flex-1 basis-40 space-y-1 break-words font-mono text-hint text-bb-text">
            <div className="tabular-nums">{status} · {position}</div>
            {latest.map((item, i) => (
              <p key={i} className="text-bb-text-muted">{item.command} → {item.response}</p>
            ))}
          </div>
        </div>
      </div>
      {phase === 'question' && <p role="status">{t(`dialog.onboarding.${question[step]}`)}</p>}
      {terminal && (
        <p role="status" data-testid={`simulation-${phase}`}>
          {phase === 'complete' ? t('dialog.onboarding.complete') :
            phase === 'failed' ? t('panels.machine.job_progress.state.failed') : t('dialog.onboarding.stopped')}
        </p>
      )}
      <div className="flex flex-wrap items-center justify-end gap-2">
        {phase !== 'running' && (
          <Button className="mr-auto" onClick={onBack}>{t('dialog.onboarding.back_button')}</Button>
        )}
        {terminal && (
          <Button tone="primary" onClick={onRetry}>{t('dialog.onboarding.try_again')}</Button>
        )}
        {phase === 'ready' && (
          <Button tone="primary" onClick={runner.run} data-testid="simulation-run">
            {t('dialog.quality_test.start')}
          </Button>
        )}
        {phase === 'running' && (
          <Button size="hero" fill tone="danger" onClick={runner.stop} data-testid="simulation-stop">
            {t('dialog.quality_test.stop')}
          </Button>
        )}
        {phase === 'question' && (
          <>
            <Button data-testid="simulation-no" onClick={() => runner.answer(false)}>{t('dialog.onboarding.no')}</Button>
            <Button data-testid="simulation-yes" onClick={() => runner.answer(true)}>{t('dialog.onboarding.yes')}</Button>
          </>
        )}
      </div>
    </>
  );
}

export function TryStep() {
  const { t } = useTranslation();
  const triage = useOnboardingStore((s) => s.triage);
  const goToStep = useOnboardingStore((s) => s.goToStep);
  const [attempt, setAttempt] = useState(0);
  const [controller, setController] = useState<SimulationController>(
    () => simulationController(triage?.matched_adapter) ?? 'grbl',
  );
  return (
    <div className="space-y-3 text-label text-bb-text">
      <p className="text-hint text-bb-text-muted">{t('dialog.onboarding.simulation_note')}</p>
      <Select
        label={t('controller_choice.controller')}
        value={controller}
        options={controllers.map((value) => ({
          value, label: t(`controller_choice.option_${value}`),
        }))}
        onChange={(value) => setController(controllers.find((item) => item === value) ?? controller)}
      />
      <Practice
        key={`${controller}-${attempt}`}
        controller={controller}
        onBack={() => goToStep(triage ? 'found' : 'scan')}
        onRetry={() => setAttempt((previous) => previous + 1)}
      />
    </div>
  );
}
