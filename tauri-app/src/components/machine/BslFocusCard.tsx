import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { ChevronDown, ChevronUp, RefreshCw } from '../../icons';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import type { GalvoProfileSource } from '../../types/machine';
import type { Project } from '../../types/project';
import { machineService } from '../../services/machineService';
import { useMachineStore } from '../../stores/machineStore';
import { Tooltip } from '../shared/Tooltip';
import { Select } from '../shared/Select';
import { ToolButton } from '../shared/ToolButton';
import { BslAutofocus } from './BslAutofocus';
import { BSL_CARD, BSL_CARD_TITLE, BSL_READOUT } from './bslUi';

// A native step needs 200 pulses for each ramp. The service validates
// the selected distance again against the connected profile.
const LIFT_STEPS_MM = [0.1, 0.5, 1, 2, 5, 10];

/**
 * Lift and autofocus for the laser. The lift position is the controller's own
 * counter turned into millimetres with the profile's measured lift step, and
 * it is only read when asked: on a click, after a lift step or after autofocus.
 */
export function BslFocusCard({ cameraHeight = false, onSetup, project, sources, ready, zAxisIndex, liftHalfMmPulses }: {
  project?: Project | null;
  onSetup?(): void;
  sources: GalvoProfileSource[]; ready: boolean;
  cameraHeight?: boolean; zAxisIndex: number; liftHalfMmPulses?: number | null;
}) {
  const { t, i18n } = useTranslation();
  const [pulses, setPulses] = useState<number | null>(null);
  // An autofocus result belongs to one lift position. A manual step may
  // have moved the lift even if its acknowledgement never arrives.
  const [liftRevision, invalidateFocus] = useState(0);
  const [measuring, setMeasuring] = useState(false);
  const [pendingAction, setPendingAction] = useState<'refresh' | 'up' | 'down' | 'afterFocus' | null>(null);
  const pending = pendingAction !== null;
  const stepMm = useMachineStore(s => s.bslLiftStepMm);
  const scale = Math.abs(liftHalfMmPulses ?? 0);
  const validScale = Number.isInteger(scale) && scale >= 200 && scale <= 6400;
  const options = LIFT_STEPS_MM
    .filter(mm => validScale && Math.round(mm * 2 * scale) >= 400)
    .map(mm => ({ value: String(mm), label: `${mm.toLocaleString(i18n.language)} mm` }));
  // A changed calibration must never silently substitute a larger step.
  const validStep = options.some(option => option.value === String(stepMm));
  const [error, setError] = useState('');

  async function read(action: 'up' | 'down' | 'refresh' | 'afterFocus' = 'refresh') {
    if (!ready || pending) return;
    const moving = action === 'up' || action === 'down';
    if (moving && !validStep) return;
    if (moving) {
      invalidateFocus(value => value + 1);
      setPulses(null);
    }
    setPendingAction(action);
    setError('');
    try {
      const report = moving
        ? await machineService.stepBslLift(action === 'up', stepMm)
        : await machineService.readBslAxes();
      const next = report.axes[report.configured_z_axis ?? zAxisIndex]?.pulses_from_sdk_default ?? null;
      if (!moving && (next === null || (action === 'refresh' && next !== pulses))) {
        invalidateFocus(value => value + 1);
      }
      setPulses(next);
    } catch (e) {
      if (!moving) invalidateFocus(value => value + 1);
      setPulses(null);
      setError(localizeBackendMessage(backendErrorMessage(e)));
    } finally {
      setPendingAction(null);
    }
  }

  // The profile's step is signed for an upward move, so a raised lift reads positive.
  const raisedMm = pulses !== null && liftHalfMmPulses ? pulses / (2 * liftHalfMmPulses) : null;
  const position = raisedMm === null
    ? 'Z —'
    : `Z ${raisedMm.toLocaleString(i18n.language, { minimumFractionDigits: 2, maximumFractionDigits: 2, signDisplay: 'exceptZero' })} mm`;
  const stepHint = t('dialog.device_settings.bsl_lift_step', { step: stepMm.toLocaleString(i18n.language) });
  const liftUp = () => void read('up');
  const liftDown = () => void read('down');
  // On the G3 both direction buttons can advance the same counter.
  // A pulse delta verifies a commanded jog, not the head's position.
  const hasLift = !!liftHalfMmPulses;
  const showCounter = hasLift && !cameraHeight;
  const afterFocus = () => void read('afterFocus');
  const manualControls = options.length > 0 && (
    <div className="flex shrink-0 items-center gap-1.5">
      <Select hideLabel label={t('panels.machine.jog.step_size_mm')} selectClassName="w-[5.5rem]"
        disabled={!ready || pending || measuring} options={options} value={validStep ? String(stepMm) : '—'}
        onChange={value => useMachineStore.setState({ bslLiftStepMm: Number(value) })} />
      <ToolButton label={t('dialog.device_settings.bsl_lift_up')} icon={<ChevronUp size={16} aria-hidden />}
        hint={validStep ? `${t('dialog.device_settings.bsl_lift_up')} · ${stepHint}` : t('panels.machine.jog.step_size_mm')} busy={pendingAction === 'up'}
        disabled={!validStep || !ready || pending || measuring} onClick={liftUp} />
      <ToolButton label={t('dialog.device_settings.bsl_lift_down')} icon={<ChevronDown size={16} aria-hidden />}
        hint={validStep ? `${t('dialog.device_settings.bsl_lift_down')} · ${stepHint}` : t('panels.machine.jog.step_size_mm')} busy={pendingAction === 'down'}
        disabled={!validStep || !ready || pending || measuring} onClick={liftDown} />
    </div>
  );
  const positionLabel = t('dialog.device_settings.bsl_lift_position');
  const positionHint = raisedMm === null
    ? `${positionLabel} · ${t('dialog.device_settings.bsl_lift_not_read')}` : positionLabel;

  return <section className={BSL_CARD} aria-label={t('dialog.device_settings.bsl_focus')}>
    <div className="flex flex-wrap items-center justify-between gap-1.5">
      <h3 className={BSL_CARD_TITLE}>{t('dialog.device_settings.bsl_focus')}</h3>
      {showCounter && <div className="flex items-center gap-2">
        <Tooltip label={positionHint}>
          <span role="status" aria-label={positionHint}
            className={raisedMm === null ? 'font-mono text-bb-text-muted' : BSL_READOUT}>
            {pendingAction === 'up' || pendingAction === 'down' ? '…' : position}
          </span>
        </Tooltip>
        <ToolButton label={t('dialog.device_settings.bsl_read_lift')} icon={<RefreshCw size={16} aria-hidden />}
          tone="quiet" busy={pendingAction === 'refresh'}
          disabled={!ready || pending || measuring} onClick={() => void read()} />
      </div>}
    </div>
    {error && <p role="alert" className="text-bb-warning-fg">{error}</p>}
    {sources.length > 0
      ? <BslAutofocus onSetup={onSetup} project={project} onBusy={setMeasuring} sources={sources} ready={ready && !pending}
          manualControls={manualControls} liftRevision={liftRevision} onMoved={showCounter ? afterFocus : undefined} />
      : hasLift && <div className="flex justify-center">{manualControls}</div>}
  </section>;
}
