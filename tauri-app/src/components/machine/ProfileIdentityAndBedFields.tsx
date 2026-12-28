import { useState } from 'react';
import { machineService } from '../../services/machineService';
import { useRemoteHostStore } from '../../stores/remoteHostStore';
import { Button } from '../shared/Button';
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

function TopwisdomReading({ displayUnit }: { displayUnit: DisplayUnit }) {
  const { t } = useTranslation();
  const [reading, setReading] = useState<Awaited<ReturnType<typeof machineService.readTopwisdomUsb>>>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const length = (mm: number) => displayUnit === 'mm' ? mm : roundDisplayLength(mmToDisplay(mm, displayUnit), displayUnit);
  const unit = lengthUnitLabel(displayUnit);

  const read = async () => {
    setReading(undefined);
    setError('');
    setBusy(true);
    try {
      setReading(await machineService.readTopwisdomUsb());
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="col-span-full space-y-1 text-label">
      <p>{t('dialog.machine_profile.topwisdom_read_hint')}</p>
      <Button busy={busy} disabled={busy} onClick={() => void read()} data-testid="topwisdom-read">
        {t('dialog.device_settings.bsl_setup_read_laser')} ({t('dialog.machine_profile.device_file_status_experimental')})
      </Button>
      {reading && <p role="status">
        {length(reading.width_mm)} × {length(reading.height_mm)} {unit} · {t('dialog.print_and_cut.machine_position_heading')} {t('panels.move.axis_x')} {length(reading.x_mm)} {unit}, {t('panels.move.axis_y')} {length(reading.y_mm)} {unit}
      </p>}
      {error && <p role="alert">{error}</p>}
    </div>
  );
}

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

const EXHAUST_DIRECTIONS = ['off', 'rear', 'front', 'left', 'right'];

export function ProfileIdentityAndBedFields({
  profile,
  features,
  displayUnit,
  speedTimeUnit,
  includeIdentityFields = false,
  updateField,
}: ProfileIdentityAndBedFieldsProps) {
  const remote = useRemoteHostStore((state) => state.enabled);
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
      {profile.firmware_type.trim().toLowerCase() === 'grbl' && (
        <Toggle
          label={t('dialog.device_settings.grbl_auto_bed', 'Use controller travel as bed size on connect')}
          checked={!!profile.grbl_use_controller_bed}
          onChange={(v) => updateField('grbl_use_controller_bed', v)}
        />
      )}
      {!profile.galvo && !profile.rotary_enabled && (
        <Select
          label={t('dialog.device_settings.exhaust', 'Engrave toward exhaust (0° layers)')}
          value={profile.exhaust_direction ?? 'off'}
          options={EXHAUST_DIRECTIONS.map((value, index) => ({
            value, label: [
              t('dialog.device_settings.layer_direction', 'Use layer direction'),
              t('dialog.device_settings.exhaust_rear', 'Rear'),
              t('dialog.device_settings.exhaust_front', 'Front'),
              t('dialog.device_settings.exhaust_left', 'Left'),
              t('dialog.device_settings.exhaust_right', 'Right'),
            ][index],
          }))}
          onChange={(v) => updateField('exhaust_direction', v === 'off' ? null : v as MachineProfile['exhaust_direction'])}
        />
      )}
      {!remote && profile.firmware_type.trim().toLowerCase() === 'topwisdom' && (
        <TopwisdomReading key={profile.id} displayUnit={displayUnit} />
      )}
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
