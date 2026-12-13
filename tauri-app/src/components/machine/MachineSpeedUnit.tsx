import { useTranslation } from 'react-i18next';
import { useAppStore } from '../../stores/appStore';
import { speedUnitLabel, type SpeedTimeUnit } from '../../utils/speedUnits';
import { Select } from '../shared/Select';

const timeUnits = ['minutes', 'seconds'] as const;

export function MachineSpeedUnit({ value, onChange }: {
  value?: SpeedTimeUnit | null;
  onChange: (unit: SpeedTimeUnit | null) => void;
}) {
  const { t } = useTranslation();
  const unit = useAppStore(s => s.settings?.display_unit);
  const global = useAppStore(s => s.settings?.speed_time_unit);
  return (
    <Select
      label={t('dialog.settings.speed_time_unit')}
      value={value ?? ''}
      options={[
        { value: '', label: `${t('marking.app_default')} (${speedUnitLabel(unit, global)})` },
        ...timeUnits.map(time => ({ value: time, label: speedUnitLabel(unit, time) })),
      ]}
      onChange={next => onChange(next === 'seconds' || next === 'minutes' ? next : null)}
    />
  );
}
