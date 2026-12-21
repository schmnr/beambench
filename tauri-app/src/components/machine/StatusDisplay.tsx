import { useSpeedTimeUnit } from '../../hooks/useSpeedTimeUnit';
import { useTranslation } from 'react-i18next';
import { useMachineStore } from '../../stores/machineStore';
import { useAppStore } from '../../stores/appStore';
import { formatSpeedForDisplay, speedUnitLabel } from '../../utils/speedUnits';

/** One muted line with the controller's feed, laser S output and overrides. */
export function StatusDisplay() {
  const { t } = useTranslation();
  const machineStatus = useMachineStore((s) => s.machineStatus);
  const showMotionTelemetry = useMachineStore((s) => s.capabilities != null && s.runtimeControllerModel !== 'bsl');
  const ready = useMachineStore((s) => s.sessionState === 'ready');
  const displayUnit = useAppStore((s) => s.settings?.display_unit) ?? 'mm';
  const speedTimeUnit = useSpeedTimeUnit();

  if (!machineStatus || !showMotionTelemetry) {
    return null;
  }

  const { feed_rate, spindle_speed, feed_override, spindle_override, rapid_override } = machineStatus;
  const overridesChanged = feed_override !== 100 || spindle_override !== 100 || rapid_override !== 100;
  const showMotion = !ready || machineStatus.run_state !== 'idle' || feed_rate !== 0 || spindle_speed !== 0;
  if (!showMotion && !overridesChanged) return null;
  // Values never break; the line wraps between label/value pairs (and inside a long label).
  const value = 'whitespace-nowrap font-medium text-bb-text-soft';

  return (
    <div
      className="flex flex-wrap justify-between gap-x-2.5 gap-y-0.5 text-label text-bb-text-muted"
      data-testid="move-status-telemetry"
    >
      {showMotion && <>
        <span>
          {t('panels.machine.status.feed_label')}{' '}
          <span className="whitespace-nowrap">
            <b className={value}>{formatSpeedForDisplay(feed_rate, displayUnit, speedTimeUnit)}</b>{' '}
            {speedUnitLabel(displayUnit, speedTimeUnit)}
          </span>
        </span>
        <span>
          {t('panels.machine.status.spindle_label')} <b className={value}>{spindle_speed}</b>
        </span>
      </>}
      {overridesChanged && <span>
        {t('panels.machine.status.overrides_label')}{' '}
        <b className={value}>
          {t('panels.machine.status.feed_short')}{feed_override}% {t('panels.machine.status.spindle_short')}{spindle_override}% {t('panels.machine.status.rapid_short')}{rapid_override}%
        </b>
      </span>}
    </div>
  );
}
