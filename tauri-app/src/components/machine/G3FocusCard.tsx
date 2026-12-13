import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { ChevronDown, ChevronUp, RefreshCw } from '../../icons';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import { machineService } from '../../services/machineService';
import { Tooltip } from '../shared/Tooltip';
import { G3Autofocus } from './G3Autofocus';
import { G3_CARD, G3_CARD_TITLE, G3_ICON_BTN, G3_READOUT } from './g3Ui';

/**
 * Lift and autofocus for the G3. The lift position is the controller's own
 * counter turned into millimetres with the profile's measured lift step, and
 * it is only read when asked: on a click, after a lift step or after autofocus.
 */
export function G3FocusCard({ sources, ready, zAxisIndex, liftHalfMmPulses, canCenter }: {
  sources: { id: string; name?: string }[]; ready: boolean;
  canCenter?: boolean;
  zAxisIndex: number; liftHalfMmPulses?: number | null;
}) {
  const { t, i18n } = useTranslation();
  const [pulses, setPulses] = useState<number | null>(null);
  const [measuring, setMeasuring] = useState(false);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState('');

  async function read(direction?: 'up' | 'down') {
    if (!ready || pending) return;
    setPending(true);
    setError('');
    try {
      const report = direction
        ? await machineService.stepBslLift(direction === 'up')
        : await machineService.readBslAxes();
      setPulses(report.axes[report.configured_z_axis ?? zAxisIndex]?.pulses_from_sdk_default ?? null);
    } catch (e) {
      setPulses(null);
      setError(localizeBackendMessage(backendErrorMessage(e)));
    } finally {
      setPending(false);
    }
  }

  // The profile's step is signed for an upward move, so a raised lift reads positive.
  const raisedMm = pulses !== null && liftHalfMmPulses ? pulses / (2 * liftHalfMmPulses) : null;
  const position = raisedMm === null
    ? t('dialog.device_settings.g3_lift_not_read')
    : `Z ${raisedMm.toLocaleString(i18n.language, { minimumFractionDigits: 2, maximumFractionDigits: 2, signDisplay: 'exceptZero' })} mm`;
  return <section className={G3_CARD} aria-label={t('dialog.device_settings.g3_focus')}>
    <h3 className={G3_CARD_TITLE}>{t('dialog.device_settings.g3_focus')}</h3>
    {liftHalfMmPulses != null && liftHalfMmPulses !== 0 && <div className="flex items-center justify-between gap-2">
      <div className="min-w-0">
        <p className="text-bb-text-muted">{t('dialog.device_settings.g3_lift_position')}</p>
        <p role="status" className={raisedMm === null ? 'text-bb-text-muted' : G3_READOUT}>{position}</p>
      </div>
      <div className="flex shrink-0 items-center gap-1">
        <Tooltip label={t('dialog.device_settings.g3_read_lift')}>
          <button type="button" className={G3_ICON_BTN} disabled={!ready || pending || measuring} onClick={() => void read()}
            aria-label={t('dialog.device_settings.g3_read_lift')}>
            <RefreshCw size={14} aria-hidden />
          </button>
        </Tooltip>
        <Tooltip label={t('dialog.device_settings.g3_lift_up')}>
          <button type="button" className={G3_ICON_BTN} disabled={!ready || pending || measuring} onClick={() => void read('up')}
            aria-label={t('dialog.device_settings.g3_lift_up')}>
            <ChevronUp size={16} aria-hidden />
          </button>
        </Tooltip>
        <Tooltip label={t('dialog.device_settings.g3_lift_down')}>
          <button type="button" className={G3_ICON_BTN} disabled={!ready || pending || measuring} onClick={() => void read('down')}
            aria-label={t('dialog.device_settings.g3_lift_down')}>
            <ChevronDown size={16} aria-hidden />
          </button>
        </Tooltip>
      </div>
    </div>}
    {liftHalfMmPulses != null && liftHalfMmPulses !== 0 && <p className="text-bb-text-muted">
      {t('dialog.device_settings.g3_lift_step', { step: (0.5).toLocaleString(i18n.language) })}
    </p>}
    {error && <p role="alert" className="text-bb-warning-fg">{error}</p>}
    <G3Autofocus onBusy={setMeasuring} canCenter={canCenter} sources={sources} ready={ready && !pending}
      onMoved={liftHalfMmPulses ? () => void read() : undefined} />
  </section>;
}
