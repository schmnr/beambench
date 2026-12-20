import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { ChevronDown, ChevronUp, RefreshCw } from '../../icons';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import type { GalvoProfileSource } from '../../types/machine';
import type { Project } from '../../types/project';
import { machineService } from '../../services/machineService';
import { Button } from '../shared/Button';
import { Tooltip } from '../shared/Tooltip';
import { BslAutofocus } from './BslAutofocus';
import { BSL_CARD, BSL_CARD_TITLE, BSL_READOUT } from './bslUi';

/**
 * Lift and autofocus for the laser. The lift position is the controller's own
 * counter turned into millimetres with the profile's measured lift step, and
 * it is only read when asked: on a click, after a lift step or after autofocus.
 */
export function BslFocusCard({ project, sources, ready, zAxisIndex, liftHalfMmPulses, canCenter }: {
  project?: Project | null;
  sources: GalvoProfileSource[]; ready: boolean;
  canCenter?: boolean;
  zAxisIndex: number; liftHalfMmPulses?: number | null;
}) {
  const { t, i18n } = useTranslation();
  const [pulses, setPulses] = useState<number | null>(null);
  // An autofocus result belongs to one lift position. A manual step may
  // have moved the lift even if its acknowledgement never arrives.
  const [liftRevision, invalidateFocus] = useState(0);
  const [measuring, setMeasuring] = useState(false);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState('');

  async function read(action: 'up' | 'down' | 'refresh' | 'afterFocus' = 'refresh') {
    if (!ready || pending) return;
    const moving = action === 'up' || action === 'down';
    if (moving) invalidateFocus(value => value + 1);
    setPending(true);
    setError('');
    try {
      const report = moving
        ? await machineService.stepBslLift(action === 'up')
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
      setPending(false);
    }
  }

  // The profile's step is signed for an upward move, so a raised lift reads positive.
  const raisedMm = pulses !== null && liftHalfMmPulses ? pulses / (2 * liftHalfMmPulses) : null;
  const position = raisedMm === null
    ? t('dialog.device_settings.bsl_lift_not_read')
    : `Z ${raisedMm.toLocaleString(i18n.language, { minimumFractionDigits: 2, maximumFractionDigits: 2, signDisplay: 'exceptZero' })} mm`;
  const liftUp = () => void read('up');
  const liftDown = () => void read('down');
  const afterFocus = () => void read('afterFocus');
  return <section className={BSL_CARD} aria-label={t('dialog.device_settings.bsl_focus')}>
    <h3 className={BSL_CARD_TITLE}>{t('dialog.device_settings.bsl_focus')}</h3>
    {liftHalfMmPulses != null && liftHalfMmPulses !== 0 && <div className="flex items-center justify-between gap-2">
      <div className="min-w-0">
        <p className="text-bb-text-muted">{t('dialog.device_settings.bsl_lift_position')}</p>
        <p role="status" className={raisedMm === null ? 'text-bb-text-muted' : BSL_READOUT}>{position}</p>
      </div>
      <div className="flex shrink-0 items-center gap-1">
        <Tooltip label={t('dialog.device_settings.bsl_read_lift')}>
          <Button className="w-bb-control !px-0" disabled={!ready || pending || measuring} onClick={() => void read()}
            aria-label={t('dialog.device_settings.bsl_read_lift')} icon={<RefreshCw size={14} aria-hidden />} />
        </Tooltip>
        <Tooltip label={t('dialog.device_settings.bsl_lift_up')}>
          <Button className="w-bb-control !px-0" disabled={!ready || pending || measuring} onClick={liftUp}
            aria-label={t('dialog.device_settings.bsl_lift_up')} icon={<ChevronUp size={16} aria-hidden />} />
        </Tooltip>
        <Tooltip label={t('dialog.device_settings.bsl_lift_down')}>
          <Button className="w-bb-control !px-0" disabled={!ready || pending || measuring} onClick={liftDown}
            aria-label={t('dialog.device_settings.bsl_lift_down')} icon={<ChevronDown size={16} aria-hidden />} />
        </Tooltip>
      </div>
    </div>}
    {liftHalfMmPulses != null && liftHalfMmPulses !== 0 && <p className="text-bb-text-muted">
      {t('dialog.device_settings.bsl_lift_step', { step: (0.5).toLocaleString(i18n.language) })}
    </p>}
    {error && <p role="alert" className="text-bb-warning-fg">{error}</p>}
    {sources.length > 0 && <BslAutofocus project={project} onBusy={setMeasuring} canCenter={canCenter} sources={sources} ready={ready && !pending}
      liftRevision={liftRevision} onMoved={liftHalfMmPulses ? afterFocus : undefined} />}
  </section>;
}
