import { useTranslation } from 'react-i18next';
import { useAppStore } from '../../stores/appStore';
import { speedUnitLabel, type SpeedTimeUnit } from '../../utils/speedUnits';

const timeUnits = ['minutes', 'seconds'] as const;

export function MachineSpeedUnit({ value, onChange }: {
  value?: SpeedTimeUnit | null;
  onChange: (unit: SpeedTimeUnit | null) => void;
}) {
  const { t } = useTranslation();
  const unit = useAppStore(s => s.settings?.display_unit);
  const global = useAppStore(s => s.settings?.speed_time_unit);
  return (
    <label className="flex items-center justify-between gap-2 text-xs text-bb-text">
      {t('dialog.settings.speed_time_unit')}
      <select className="rounded border border-bb-border bg-bb-input px-2 py-1"
        value={value ?? ''} onChange={event => {
          const next = event.target.value;
          onChange(next === 'seconds' || next === 'minutes' ? next : null);
        }}>
        <option value="">{t('marking.app_default')} ({speedUnitLabel(unit, global)})</option>
        {timeUnits.map(time =>
          <option key={time} value={time}>{speedUnitLabel(unit, time)}</option>)}
      </select>
    </label>
  );
}
