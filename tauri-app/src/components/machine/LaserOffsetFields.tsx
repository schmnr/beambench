import { useTranslation } from 'react-i18next';
import { Toggle } from '../shared/Toggle';
import { NumberInput } from '../shared/NumberInput';
import type { MachineProfile } from '../../types/machine';
import {
  type DisplayUnit,
  displayToMm,
  labelWithUnit,
  lengthStep,
  lengthUnitLabel,
  mmToDisplay,
  roundDisplayLength,
} from '../../utils/lengthUnits';

interface LaserOffsetFieldsProps {
  profile: Pick<MachineProfile, 'enable_laser_offset' | 'laser_offset_x' | 'laser_offset_y'>;
  displayUnit: DisplayUnit;
  onChangeEnabled: (value: boolean) => void;
  onChangeX: (value: number) => void;
  onChangeY: (value: number) => void;
}

const MAX_LASER_OFFSET_MM = 500;

export function LaserOffsetFields({
  profile,
  displayUnit,
  onChangeEnabled,
  onChangeX,
  onChangeY,
}: LaserOffsetFieldsProps) {
  const { t } = useTranslation();
  const enabled = profile.enable_laser_offset ?? false;

  return (
    <div className="space-y-1" data-testid="laser-offset-fields">
      <Toggle
        label={t('dialog.device_settings.enable_laser_offset')}
        checked={enabled}
        onChange={onChangeEnabled}
        className="w-full"
        labelFirst
      />
      {enabled && (
        <>
          <NumberInput
            label={labelWithUnit(
              t('dialog.device_settings.laser_offset_x'),
              lengthUnitLabel(displayUnit),
            )}
            value={roundDisplayLength(
              mmToDisplay(profile.laser_offset_x ?? 0, displayUnit),
              displayUnit,
            )}
            onChange={(value) => onChangeX(displayToMm(value, displayUnit))}
            min={mmToDisplay(-MAX_LASER_OFFSET_MM, displayUnit)}
            max={mmToDisplay(MAX_LASER_OFFSET_MM, displayUnit)}
            step={lengthStep(displayUnit, 0.1, 0.005)}
          />
          <NumberInput
            label={labelWithUnit(
              t('dialog.device_settings.laser_offset_y'),
              lengthUnitLabel(displayUnit),
            )}
            value={roundDisplayLength(
              mmToDisplay(profile.laser_offset_y ?? 0, displayUnit),
              displayUnit,
            )}
            onChange={(value) => onChangeY(displayToMm(value, displayUnit))}
            min={mmToDisplay(-MAX_LASER_OFFSET_MM, displayUnit)}
            max={mmToDisplay(MAX_LASER_OFFSET_MM, displayUnit)}
            step={lengthStep(displayUnit, 0.1, 0.005)}
          />
          <div className="text-hint text-bb-text-muted">
            {t('dialog.device_settings.laser_offset_help')}
          </div>
        </>
      )}
    </div>
  );
}
