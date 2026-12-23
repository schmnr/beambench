import { useTranslation } from 'react-i18next';
import {
  BSL_Z_MAX_DOWN_MM,
  DEFAULT_GALVO_Z_AXIS,
  type GalvoZAxisConfig,
  type MachineProfile,
} from '../../types/machine';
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
import { DeviceSection } from './DeviceSection';
import { NumberInput } from '../shared/NumberInput';
import { Toggle } from '../shared/Toggle';

const WARNING_BOX_CLASS =
  'rounded-bb-control border border-bb-warning-border bg-bb-warning-bg px-2.5 py-1.5 text-label text-bb-warning-fg';

interface ProfileGalvoZAxisSectionProps {
  profile: MachineProfile;
  features: ReturnType<typeof machineCapabilities>;
  displayUnit: DisplayUnit;
  updateField: ProfileFieldUpdater;
}

export function ProfileGalvoZAxisSection({
  profile,
  features,
  displayUnit,
  updateField,
}: ProfileGalvoZAxisSectionProps) {
  const { t } = useTranslation();

  if (!features.genericGalvoZProfile || !profile.galvo) {
    return null;
  }

  const zAxis: GalvoZAxisConfig = {
    ...DEFAULT_GALVO_Z_AXIS,
    ...(profile.galvo.z_axis ?? {}),
  };

  const updateZAxis = (patch: Partial<GalvoZAxisConfig>) => {
    if (!profile.galvo) return;
    updateField('galvo', {
      ...profile.galvo,
      z_axis: { ...zAxis, ...patch },
    });
  };

  const maxLimitMm = features.bsl ? BSL_Z_MAX_DOWN_MM : 200;

  return (
    <DeviceSection testId="galvo-z-axis-settings" title={t('dialog.device_settings.galvo_z_axis')}>
      <Toggle
        testId="galvo-z-axis-enabled-toggle"
        label={t('dialog.device_settings.galvo_z_axis_enable')}
        checked={zAxis.enabled}
        onChange={(enabled) => updateZAxis({ enabled })}
        className="w-full"
        labelFirst
      />
      {zAxis.enabled && (
        <>
          {features.bsl && (
            <div className={WARNING_BOX_CLASS}>
              {t('dialog.device_settings.galvo_z_axis_bsl_note', { max: BSL_Z_MAX_DOWN_MM })}
            </div>
          )}
          <NumberInput
            testId="galvo-z-axis-steps-per-mm"
            label={t('dialog.device_settings.galvo_z_axis_steps_per_mm')}
            value={zAxis.steps_per_mm}
            onChange={(v) => updateZAxis({ steps_per_mm: Math.max(1, v) })}
            min={1}
            max={100000}
            step={10}
          />
          <NumberInput
            testId="galvo-z-axis-max-travel"
            label={labelWithUnit(
              t('dialog.device_settings.galvo_z_axis_max_travel'),
              lengthUnitLabel(displayUnit),
            )}
            value={roundDisplayLength(
              mmToDisplay(Math.min(zAxis.max_travel_mm, maxLimitMm), displayUnit),
              displayUnit,
            )}
            onChange={(v) =>
              updateZAxis({
                max_travel_mm: Math.min(maxLimitMm, Math.max(0.5, displayToMm(v, displayUnit))),
              })
            }
            min={mmToDisplay(0.5, displayUnit)}
            max={roundDisplayLength(mmToDisplay(maxLimitMm, displayUnit), displayUnit)}
            step={lengthStep(displayUnit, 1, 0.05)}
          />
          {!features.bsl && (
            <Toggle
              testId="galvo-z-axis-reverse-toggle"
              label={t('dialog.device_settings.galvo_z_axis_reverse')}
              checked={zAxis.reverse}
              onChange={(reverse) => updateZAxis({ reverse })}
              className="w-full"
              labelFirst
            />
          )}
        </>
      )}
    </DeviceSection>
  );
}
