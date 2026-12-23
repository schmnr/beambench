import { useTranslation } from 'react-i18next';
import { BED_DIMENSION_MAX_MM, type MachineProfile } from '../../types/machine';
import { SERIAL_BAUD_RATE_OPTIONS } from '../../constants/serial';
import type { machineCapabilities } from '../../utils/machineCapabilities';
import type { ProfileFieldUpdater } from '../../utils/profileDraft';
import {
  type DisplayUnit,
  displayToMm,
  labelWithUnit,
  lengthStep,
  lengthUnitLabel,
  mmToDisplay,
  roundDisplayLength,
} from '../../utils/lengthUnits';
import {
  type SpeedTimeUnit,
  displaySpeedToMmMin,
  speedInputValue,
  speedStepForUnit,
  speedUnitLabel,
} from '../../utils/speedUnits';
import { TextInput } from '../shared/TextInput';
import { NumberInput } from '../shared/NumberInput';
import { Toggle } from '../shared/Toggle';
import { Select } from '../shared/Select';
import { MachineSpeedUnit } from './MachineSpeedUnit';
import { HomeOnConnectSetting } from './HomeOnConnectSetting';

interface ProfileIdentityAndBedFieldsProps {
  profile: MachineProfile;
  features: ReturnType<typeof machineCapabilities>;
  displayUnit: DisplayUnit;
  speedTimeUnit: SpeedTimeUnit;
  /**
   * When false (Device Settings Machine tab), shows active-machine bed/speed/homing/origin controls.
   * When true (Profiles tab & Machine Profile dialog), additionally includes identity fields (name, baud rate, firmware, notes).
   */
  includeIdentityFields?: boolean;
  updateField: ProfileFieldUpdater;
}

export function ProfileIdentityAndBedFields({
  profile,
  features,
  displayUnit,
  speedTimeUnit,
  includeIdentityFields = false,
  updateField,
}: ProfileIdentityAndBedFieldsProps) {
  const { t } = useTranslation();
  const isProfileEditor = includeIdentityFields;

  const originOptions = [
    { value: 'bottom_left', label: t('dialog.device_settings.origin_bottom_left') },
    { value: 'top_left', label: t('dialog.device_settings.origin_top_left') },
    { value: 'top_right', label: t('dialog.device_settings.origin_top_right') },
  ];

  const widthLabel = isProfileEditor
    ? t('dialog.device_settings.width_mm')
    : t('dialog.device_settings.bed_width');
  const heightLabel = isProfileEditor
    ? t('dialog.device_settings.height_mm')
    : t('dialog.device_settings.bed_height');
  const maxSpeedLabel = isProfileEditor
    ? t('dialog.device_settings.max_speed_short')
    : t('dialog.device_settings.max_speed');
  const maxPowerLabel = isProfileEditor
    ? t('dialog.device_settings.max_power_short')
    : t('dialog.device_settings.max_power');

  return (
    <>
      {isProfileEditor && (
        <TextInput
          label={t('dialog.device_settings.name')}
          value={profile.name}
          onChange={(v) => updateField('name', v)}
        />
      )}
      <NumberInput
        label={labelWithUnit(widthLabel, lengthUnitLabel(displayUnit))}
        value={roundDisplayLength(mmToDisplay(profile.bed_width_mm, displayUnit), displayUnit)}
        onChange={(v) => updateField('bed_width_mm', displayToMm(v, displayUnit))}
        min={mmToDisplay(1, displayUnit)}
        max={mmToDisplay(BED_DIMENSION_MAX_MM, displayUnit)}
        step={lengthStep(displayUnit, 1, 0.05)}
      />
      <NumberInput
        label={labelWithUnit(heightLabel, lengthUnitLabel(displayUnit))}
        value={roundDisplayLength(mmToDisplay(profile.bed_height_mm, displayUnit), displayUnit)}
        onChange={(v) => updateField('bed_height_mm', displayToMm(v, displayUnit))}
        min={mmToDisplay(1, displayUnit)}
        max={mmToDisplay(BED_DIMENSION_MAX_MM, displayUnit)}
        step={lengthStep(displayUnit, 1, 0.05)}
      />
      <MachineSpeedUnit
        value={profile.speed_time_unit}
        onChange={(v) => updateField('speed_time_unit', v)}
      />
      <NumberInput
        label={labelWithUnit(maxSpeedLabel, speedUnitLabel(displayUnit, speedTimeUnit))}
        value={speedInputValue(profile.max_speed_mm_min, displayUnit, speedTimeUnit)}
        onChange={(v) =>
          updateField('max_speed_mm_min', displaySpeedToMmMin(v, displayUnit, speedTimeUnit))
        }
        min={speedInputValue(100, displayUnit, speedTimeUnit)}
        max={profile.galvo ? undefined : speedInputValue(50000, displayUnit, speedTimeUnit)}
        step={speedStepForUnit(displayUnit, speedTimeUnit)}
      />
      <NumberInput
        label={maxPowerLabel}
        value={profile.max_power_percent}
        onChange={(v) => updateField('max_power_percent', v)}
        min={1}
        max={100}
      />
      {!features.galvo && (
        <>
          <Toggle
            label={t('dialog.device_settings.homing')}
            checked={profile.homing_enabled}
            onChange={(v) => updateField('homing_enabled', v)}
          />
          <HomeOnConnectSetting
            value={profile.home_on_connect ?? false}
            onChange={(v) => updateField('home_on_connect', v)}
          />
          {isProfileEditor && !features.lihuiyu && (
            <Select
              label={t('dialog.device_settings.baud_rate')}
              value={String(profile.default_baud_rate)}
              options={SERIAL_BAUD_RATE_OPTIONS}
              onChange={(v) => updateField('default_baud_rate', Number(v))}
            />
          )}
        </>
      )}
      {isProfileEditor && (
        <TextInput
          label={t('dialog.device_settings.firmware')}
          value={profile.firmware_type}
          onChange={(v) => updateField('firmware_type', v)}
        />
      )}
      {!features.galvo && (
        <Select
          label={t('dialog.device_settings.origin')}
          value={profile.origin ?? 'bottom_left'}
          options={originOptions}
          onChange={(v) => updateField('origin', v as MachineProfile['origin'])}
        />
      )}
      {isProfileEditor && (
        <TextInput
          label={t('dialog.device_settings.notes')}
          value={profile.notes}
          onChange={(v) => updateField('notes', v)}
        />
      )}
    </>
  );
}
