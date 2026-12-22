import { useTranslation } from 'react-i18next';
import { Toggle } from '../shared/Toggle';
import { NumberInput } from '../shared/NumberInput';
import { Select } from '../shared/Select';
import { Tooltip } from '../shared/Tooltip';
import type { MachineProfile, ZAxisMode } from '../../types/machine';
import { type DisplayUnit, labelWithUnit } from '../../utils/lengthUnits';
import {
  type SpeedTimeUnit,
  displaySpeedToMmMin,
  speedInputValue,
  speedStepForUnit,
  speedUnitLabel,
} from '../../utils/speedUnits';

const Z_MODE_RELATIVE = 'relative_temporary' as const;
const Z_MODE_ABSOLUTE = 'absolute_work_coord' as const;

interface ZAxisFieldsProps {
  profile: Pick<
    MachineProfile,
    'supports_z_moves' | 'z_move_feed_mm_min' | 'z_mode' | 'z_reverse_direction' | 'optimize_z_moves'
  >;
  displayUnit: DisplayUnit;
  speedTimeUnit: SpeedTimeUnit;
  onChangeSupportsZ: (value: boolean) => void;
  onChangeFeed: (value: number) => void;
  onChangeMode: (value: ZAxisMode) => void;
  onChangeReverse: (value: boolean) => void;
  onChangeOptimize: (value: boolean) => void;
}

export function ZAxisFields({
  profile,
  displayUnit,
  speedTimeUnit,
  onChangeSupportsZ,
  onChangeFeed,
  onChangeMode,
  onChangeReverse,
  onChangeOptimize,
}: ZAxisFieldsProps) {
  const { t } = useTranslation();
  const enabled = profile.supports_z_moves ?? false;
  const zModeOptions = [
    { value: Z_MODE_RELATIVE, label: t('dialog.device_settings.z_mode_relative_temporary') },
    { value: Z_MODE_ABSOLUTE, label: t('dialog.device_settings.z_mode_absolute_work_coord') },
  ];

  return (
    <div className="space-y-1" data-testid="z-axis-fields">
      <Tooltip label={t('dialog.machine_profile.supports_z_title')}>
        <div>
          <Toggle
            label={t('dialog.machine_profile.supports_z_moves')}
            checked={enabled}
            onChange={onChangeSupportsZ}
            className="w-full"
            labelFirst
          />
        </div>
      </Tooltip>
      {enabled && (
        <>
          <NumberInput
            label={labelWithUnit(
              t('dialog.machine_profile.z_feed'),
              speedUnitLabel(displayUnit, speedTimeUnit),
            )}
            value={speedInputValue(profile.z_move_feed_mm_min ?? 300, displayUnit, speedTimeUnit)}
            onChange={(value) =>
              onChangeFeed(Math.max(1, displaySpeedToMmMin(value, displayUnit, speedTimeUnit)))
            }
            min={speedInputValue(1, displayUnit, speedTimeUnit)}
            step={speedStepForUnit(displayUnit, speedTimeUnit)}
          />
          <Select
            label={t('dialog.device_settings.z_mode')}
            testId="z-mode-select"
            value={profile.z_mode ?? Z_MODE_RELATIVE}
            options={zModeOptions}
            onChange={(value) => onChangeMode(value as ZAxisMode)}
          />
          <Toggle
            label={t('dialog.device_settings.z_reverse_direction')}
            testId="z-reverse-toggle"
            checked={profile.z_reverse_direction ?? false}
            onChange={onChangeReverse}
            className="w-full"
            labelFirst
          />
          <Toggle
            label={t('dialog.device_settings.optimize_z_moves')}
            testId="z-optimize-toggle"
            checked={profile.optimize_z_moves ?? false}
            onChange={onChangeOptimize}
            className="w-full"
            labelFirst
          />
        </>
      )}
    </div>
  );
}
