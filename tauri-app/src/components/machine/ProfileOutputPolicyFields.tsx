import { useId } from 'react';
import { useTranslation } from 'react-i18next';
import type { MachineProfile } from '../../types/machine';
import type { machineCapabilities } from '../../utils/machineCapabilities';
import { airAssistMode } from '../../utils/airAssist';
import type { ProfileFieldUpdater } from '../../utils/profileDraft';
import { NumberInput } from '../shared/NumberInput';
import { Select } from '../shared/Select';
import { TextArea } from '../shared/TextArea';
import { TextInput } from '../shared/TextInput';
import { Toggle } from '../shared/Toggle';
import { SerialAdvancedFields } from './SerialAdvancedFields';
import { CustomGcodeDialectEditor } from './CustomGcodeDialectEditor';
import { ProfileLaserFramingAndFireFields, shouldShowFramingAndFire } from './ProfileMotionAndSafetyFields';

type Capabilities = ReturnType<typeof machineCapabilities>;

/**
 * G-code output policy and serial tuning apply only to G-code gantry controllers,
 * never to galvo, Ruida DSP, or Lihuiyu direct-USB controllers.
 */
export function shouldShowOutputPolicy(features: Capabilities): boolean {
  return shouldShowFramingAndFire(features);
}

interface ProfileOutputPolicyFieldsProps {
  profile: MachineProfile;
  features: Capabilities;
  updateField: ProfileFieldUpdater;
  /** Include laser-on-framing and manual fire controls inside Output policy (profile editors). */
  includeFramingAndFire?: boolean;
  /** Include air assist G-code, start/end G-code, and transfer mode controls. */
  includeGcodeTransport?: boolean;
  gcodeHelpId?: string;
}

export function ProfileOutputPolicyFields({
  profile,
  features,
  updateField,
  includeFramingAndFire = false,
  includeGcodeTransport = false,
  gcodeHelpId,
}: ProfileOutputPolicyFieldsProps) {
  const { t } = useTranslation();
  const fallbackHelpId = useId();
  const resolvedHelpId = gcodeHelpId ?? fallbackHelpId;

  if (!shouldShowOutputPolicy(features)) {
    return null;
  }

  const airCommandOptions = [
    { value: 'M7', label: 'M7' },
    { value: 'M8', label: 'M8' },
    { value: 'custom', label: t('dialog.device_settings.custom') },
  ];
  const transferModeOptions = [
    { value: 'buffered', label: t('dialog.device_settings.transfer_buffered') },
    { value: 'synchronous', label: t('dialog.device_settings.transfer_synchronous') },
  ];

  return (
    <>
      <Toggle
        label={t('dialog.device_settings.constant_power')}
        checked={profile.use_constant_power ?? false}
        onChange={(v) => updateField('use_constant_power', v)}
      />
      {includeFramingAndFire && (
        <ProfileLaserFramingAndFireFields profile={profile} updateField={updateField} />
      )}
      <Toggle
        label={t('dialog.device_settings.emit_s_every_g1')}
        checked={profile.emit_s_every_g1 ?? false}
        onChange={(v) => updateField('emit_s_every_g1', v)}
      />
      {profile.firmware_type === 'grbl' && (
        <Toggle
          label={t('dialog.device_settings.grbl_raster_clustering', 'Experimental grayscale clustering on supported GRBL controllers (buffered jobs only)')}
          checked={profile.grbl_raster_clustering ?? false}
          onChange={(v) => updateField('grbl_raster_clustering', v)}
        />
      )}
      <NumberInput
        label={t('dialog.device_settings.s_value_max')}
        value={profile.s_value_max ?? 1000}
        onChange={(v) => updateField('s_value_max', Math.max(1, Math.round(v)))}
        min={1}
        step={1}
      />
      <Toggle
        label={t('dialog.device_settings.use_g0_for_overscan')}
        checked={profile.use_g0_for_overscan ?? true}
        onChange={(v) => updateField('use_g0_for_overscan', v)}
      />
      {includeGcodeTransport && (
        <>
          {airAssistMode(profile) === 'gcode' && (
            <>
              <Select
                label={t('dialog.device_settings.air_command')}
                value={
                  (profile.air_assist_on_gcode ?? 'M7').trim() === 'M8'
                    ? 'M8'
                    : (profile.air_assist_on_gcode ?? 'M7').trim() === 'M7'
                      ? 'M7'
                      : 'custom'
                }
                options={airCommandOptions}
                onChange={(v) => {
                  if (v === 'M7' || v === 'M8') updateField('air_assist_on_gcode', v);
                }}
              />
              <TextInput
                label={t('dialog.device_settings.air_on_gcode')}
                value={profile.air_assist_on_gcode ?? 'M7'}
                onChange={(v) => updateField('air_assist_on_gcode', v)}
              />
              <TextInput
                label={t('dialog.device_settings.air_off_gcode')}
                value={profile.air_assist_off_gcode ?? 'M9'}
                onChange={(v) => updateField('air_assist_off_gcode', v)}
              />
              <NumberInput
                label={t('dialog.device_settings.air_delay')}
                value={profile.air_assist_on_delay_ms ?? 0}
                onChange={(v) =>
                  updateField('air_assist_on_delay_ms', Math.max(0, Math.round(v)))
                }
                min={0}
                step={50}
              />
            </>
          )}
          <TextArea
            label={t('dialog.device_settings.job_header')}
            value={profile.job_header_gcode ?? ''}
            onChange={(v) => updateField('job_header_gcode', v)}
            monospace
            describedBy={resolvedHelpId}
          />
          <TextArea
            label={t('dialog.device_settings.job_footer')}
            value={profile.job_footer_gcode ?? ''}
            onChange={(v) => updateField('job_footer_gcode', v)}
            monospace
            describedBy={resolvedHelpId}
          />
          <div id={resolvedHelpId} className="text-hint text-bb-text-muted">
            {t('dialog.device_settings.header_footer_help')}
          </div>
          <Select
            label={t('dialog.device_settings.streaming')}
            value={profile.transfer_mode ?? 'buffered'}
            options={transferModeOptions}
            onChange={(v) => updateField('transfer_mode', v as MachineProfile['transfer_mode'])}
          />
          {(profile.transfer_mode ?? 'buffered') === 'synchronous' && (
            <div className="text-hint text-bb-warning-fg">
              {t('dialog.device_settings.synchronous_warning')}
            </div>
          )}
        </>
      )}
      <SerialAdvancedFields
        profile={profile}
        showGrblJogMode={features.grbl}
        onChangeDtrMode={(mode) => updateField('serial_dtr_mode', mode)}
        onChangeGrblJogMode={(mode) => updateField('grbl_jog_mode', mode)}
      />
      <CustomGcodeDialectEditor
        key={profile.id}
        profile={profile}
        features={features}
        updateField={updateField}
      />
    </>
  );
}
