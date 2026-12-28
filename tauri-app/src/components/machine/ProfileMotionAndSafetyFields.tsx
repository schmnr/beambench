import { useTranslation } from 'react-i18next';
import type { MachineProfile } from '../../types/machine';
import type { machineCapabilities } from '../../utils/machineCapabilities';
import type { ProfileFieldUpdater, ProfilePatchUpdater } from '../../utils/profileDraft';
import { type DisplayUnit, labelWithUnit } from '../../utils/lengthUnits';
import {
  type SpeedTimeUnit,
  displaySpeedToMmMin,
  speedInputValue,
  speedStepForUnit,
  speedUnitLabel,
} from '../../utils/speedUnits';
import { NumberInput } from '../shared/NumberInput';
import { Select } from '../shared/Select';
import { Toggle } from '../shared/Toggle';
import { ZAxisFields } from './ZAxisFields';
import { RuidaMagicKeyField } from '../dialogs/RuidaMagicKeyField';

type Capabilities = ReturnType<typeof machineCapabilities>;

export function shouldShowProfileCapabilities(features: Capabilities): boolean {
  return !features.galvo && !features.lihuiyu;
}

export function shouldShowFramingAndFire(features: Capabilities): boolean {
  return !features.galvo && !features.ruida && !features.lihuiyu && !features.xtoolV2 &&
    !['aliencell_wifi', 'trocen', 'topwisdom'].includes(features.driver ?? '');
}

interface ProfileLaserFramingAndFireFieldsProps {
  profile: MachineProfile;
  updateField: ProfileFieldUpdater;
}

export function ProfileLaserFramingAndFireFields({
  profile,
  updateField,
}: ProfileLaserFramingAndFireFieldsProps) {
  const { t } = useTranslation();

  return (
    <>
      <Toggle
        label={t('dialog.device_settings.laser_on_framing')}
        checked={profile.laser_on_when_framing ?? false}
        onChange={(v) => updateField('laser_on_when_framing', v)}
      />
      <Toggle
        label={t('dialog.device_settings.enable_laser_fire_button')}
        checked={profile.enable_laser_fire_button ?? false}
        onChange={(v) => updateField('enable_laser_fire_button', v)}
      />
      {(profile.enable_laser_fire_button ?? false) && (
        <NumberInput
          label={t('dialog.device_settings.default_fire_power_percent')}
          value={profile.default_fire_power_percent ?? 1}
          onChange={(v) =>
            updateField('default_fire_power_percent', Math.min(100, Math.max(0.1, v)))
          }
          min={0.1}
          max={100}
          step={0.1}
        />
      )}
    </>
  );
}

const offsetAxes = ['x', 'y'] as const;

interface ProfileRuidaCapabilitiesFieldsProps {
  profile: MachineProfile;
  displayUnit: DisplayUnit;
  speedTimeUnit: SpeedTimeUnit;
  updateField: ProfileFieldUpdater;
  onPatchProfile: ProfilePatchUpdater;
}

export function ProfileRuidaCapabilitiesFields({
  profile,
  displayUnit,
  speedTimeUnit,
  updateField,
  onPatchProfile,
}: ProfileRuidaCapabilitiesFieldsProps) {
  const { t } = useTranslation();
  const ruidaTableAxisOptions = [
    { value: 'disabled', label: t('dialog.machine_profile.none') },
    { value: 'z', label: 'Z' },
    { value: 'u', label: 'U' },
  ];

  return (
    <>
      <Select
        label={t('dialog.machine_profile.ruida_table_axis')}
        value={profile.ruida_table_axis ?? 'disabled'}
        options={ruidaTableAxisOptions}
        onChange={(v) =>
          onPatchProfile({
            supports_z_moves: false,
            ruida_table_axis: v as MachineProfile['ruida_table_axis'],
          })
        }
      />
      {(profile.ruida_table_axis ?? 'disabled') !== 'disabled' && (
        <>
          <NumberInput
            label={labelWithUnit(
              t('dialog.machine_profile.ruida_table_feed'),
              speedUnitLabel(displayUnit, speedTimeUnit),
            )}
            value={speedInputValue(profile.z_move_feed_mm_min ?? 300, displayUnit, speedTimeUnit)}
            onChange={(v) =>
              updateField(
                'z_move_feed_mm_min',
                Math.max(1, displaySpeedToMmMin(v, displayUnit, speedTimeUnit)),
              )
            }
            min={speedInputValue(1, displayUnit, speedTimeUnit)}
            step={speedStepForUnit(displayUnit, speedTimeUnit)}
          />
          <Toggle
            label={t('dialog.machine_profile.ruida_job_focus')}
            checked={profile.supports_z_moves ?? false}
            onChange={(v) => updateField('supports_z_moves', v)}
          />
          {profile.supports_z_moves && (
            <>
              <Toggle
                label={t('dialog.machine_profile.ruida_reverse_table')}
                checked={profile.z_reverse_direction ?? false}
                onChange={(v) => updateField('z_reverse_direction', v)}
              />
              <p className="text-hint text-bb-text-muted">
                {t('dialog.machine_profile.ruida_job_focus_hint')}
              </p>
            </>
          )}
        </>
      )}
      <RuidaMagicKeyField
        value={profile.ruida_magic_key}
        onChange={(key) => updateField('ruida_magic_key', key)}
      />
      <Toggle
        label={t('dialog.machine_profile.ruida_two_tubes')}
        checked={profile.ruida_two_tubes ?? false}
        onChange={(v) => updateField('ruida_two_tubes', v)}
      />
      {profile.ruida_two_tubes && (
        <>
          <p className="text-hint text-bb-text-muted">{t('dialog.machine_profile.ruida_head_offset')}</p>
          {offsetAxes.map((axis) => {
            const field = `ruida_head2_offset_${axis}_mm` as const;
            return (
              <NumberInput
                key={axis}
                label={`${t('panels.sub_layer_stack.laser_tube_second')} ${axis.toUpperCase()} (mm)`}
                value={profile[field] ?? 0}
                step={0.001}
                onChange={(v) => updateField(field, v)}
                testId={field}
              />
            );
          })}
        </>
      )}
    </>
  );
}

interface ProfileCapabilitiesFieldsProps {
  profile: MachineProfile;
  features: Capabilities;
  displayUnit: DisplayUnit;
  speedTimeUnit: SpeedTimeUnit;
  updateField: ProfileFieldUpdater;
  onPatchProfile: ProfilePatchUpdater;
}

/**
 * Capability-gated Z-axis / Ruida lift-table and protocol settings.
 * Renders nothing for galvo and Lihuiyu profiles.
 */
export function ProfileCapabilitiesFields({
  profile,
  features,
  displayUnit,
  speedTimeUnit,
  updateField,
  onPatchProfile,
}: ProfileCapabilitiesFieldsProps) {
  if (!shouldShowProfileCapabilities(features)) {
    return null;
  }

  if (features.ruida) {
    return (
      <ProfileRuidaCapabilitiesFields
        profile={profile}
        displayUnit={displayUnit}
        speedTimeUnit={speedTimeUnit}
        updateField={updateField}
        onPatchProfile={onPatchProfile}
      />
    );
  }

  return (
    <ZAxisFields
      profile={profile}
      displayUnit={displayUnit}
      speedTimeUnit={speedTimeUnit}
      onChangeSupportsZ={(v) => updateField('supports_z_moves', v)}
      onChangeFeed={(v) => updateField('z_move_feed_mm_min', v)}
      onChangeMode={(v) => updateField('z_mode', v)}
      onChangeReverse={(v) => updateField('z_reverse_direction', v)}
      onChangeOptimize={(v) => updateField('optimize_z_moves', v)}
    />
  );
}
