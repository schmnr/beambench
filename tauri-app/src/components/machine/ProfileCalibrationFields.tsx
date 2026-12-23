import { useTranslation } from 'react-i18next';
import type { MachineProfile, ScanningOffsetEntry } from '../../types/machine';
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
import { X } from '../../icons';
import { NumberInput } from '../shared/NumberInput';
import { NumberStepper } from '../shared/NumberStepper';
import { Toggle } from '../shared/Toggle';
import { IconButton } from '../shared/IconButton';
import { DialogButton, dialogControlClassName } from '../shared/DialogPrimitives';
import { LaserOffsetFields } from './LaserOffsetFields';

interface ProfileCalibrationFieldsProps {
  profile: MachineProfile;
  features: ReturnType<typeof machineCapabilities>;
  displayUnit: DisplayUnit;
  speedTimeUnit: SpeedTimeUnit;
  updateField: ProfileFieldUpdater;
  onPatchProfile?: (patch: Partial<MachineProfile>) => void;
  scanningOffsetTableTestId?: string;
}

export function ProfileCalibrationFields({
  profile,
  features,
  displayUnit,
  speedTimeUnit,
  updateField,
  onPatchProfile,
  scanningOffsetTableTestId = 'scanning-offset-table',
}: ProfileCalibrationFieldsProps) {
  const { t } = useTranslation();

  return (
    <>
      <Toggle
        label={t('dialog.device_settings.enable_dot_width')}
        checked={profile.enable_dot_width ?? false}
        onChange={(v) => updateField('enable_dot_width', v)}
        className="w-full"
        labelFirst
      />
      {(profile.enable_dot_width ?? false) && (
        <NumberInput
          label={labelWithUnit(
            t('dialog.device_settings.dot_width'),
            lengthUnitLabel(displayUnit),
          )}
          value={roundDisplayLength(
            mmToDisplay(profile.dot_width_mm ?? 0, displayUnit),
            displayUnit,
          )}
          onChange={(v) => updateField('dot_width_mm', displayToMm(v, displayUnit))}
          min={mmToDisplay(0, displayUnit)}
          max={mmToDisplay(1, displayUnit)}
          step={lengthStep(displayUnit, 0.01, 0.0005)}
        />
      )}
      {!features.galvo && (
        <>
          <LaserOffsetFields
            profile={profile}
            displayUnit={displayUnit}
            onChangeEnabled={(v) => updateField('enable_laser_offset', v)}
            onChangeX={(v) => updateField('laser_offset_x', v)}
            onChangeY={(v) => updateField('laser_offset_y', v)}
            onApplyPreset={
              onPatchProfile
                ? (enabled, x, y) =>
                    onPatchProfile({
                      enable_laser_offset: enabled,
                      laser_offset_x: x,
                      laser_offset_y: y,
                    })
                : undefined
            }
          />
          <Toggle
            label={t('dialog.device_settings.enable_scanning_offset')}
            checked={profile.enable_scanning_offset ?? false}
            onChange={(v) => updateField('enable_scanning_offset', v)}
          />
          {(profile.enable_scanning_offset ?? false) && (
            <ScanningOffsetTable
              testId={scanningOffsetTableTestId}
              displayUnit={displayUnit}
              speedTimeUnit={speedTimeUnit}
              entries={profile.scanning_offsets ?? []}
              onChange={(entries) => updateField('scanning_offsets', entries)}
            />
          )}
        </>
      )}
    </>
  );
}

export function ScanningOffsetTable({
  testId = 'scanning-offset-table',
  displayUnit,
  speedTimeUnit,
  entries,
  onChange,
}: {
  testId?: string;
  displayUnit: DisplayUnit;
  speedTimeUnit: SpeedTimeUnit;
  entries: ScanningOffsetEntry[];
  onChange: (entries: ScanningOffsetEntry[]) => void;
}) {
  const { t } = useTranslation();

  const handleAdd = () => {
    onChange([...entries, { speed_mm_min: 1000, offset_mm: 0.1 }]);
  };

  const handleRemove = (index: number) => {
    onChange(entries.filter((_, i) => i !== index));
  };

  const handleUpdate = (index: number, field: keyof ScanningOffsetEntry, value: number) => {
    const updated = entries.map((entry, i) => (i === index ? { ...entry, [field]: value } : entry));
    onChange(updated);
  };

  return (
    <div className="space-y-1 pb-1" data-testid={testId}>
      <div className="flex gap-2 text-hint font-medium text-bb-text-muted">
        <span className="flex-1">
          {labelWithUnit(
            t('dialog.device_settings.speed'),
            speedUnitLabel(displayUnit, speedTimeUnit),
          )}
        </span>
        <span className="flex-1">
          {labelWithUnit(t('dialog.device_settings.offset'), lengthUnitLabel(displayUnit))}
        </span>
        <span className="w-7" />
      </div>
      {entries.map((entry, i) => (
        <div key={i} className="flex items-center gap-2">
          <NumberStepper
            value={speedInputValue(entry.speed_mm_min, displayUnit, speedTimeUnit)}
            onChange={(e) =>
              handleUpdate(
                i,
                'speed_mm_min',
                displaySpeedToMmMin(parseFloat(e.target.value) || 0, displayUnit, speedTimeUnit),
              )
            }
            containerClassName="min-w-0 flex-1"
            className={`${dialogControlClassName} w-full text-right tabular-nums`}
            min={0}
            step={speedStepForUnit(displayUnit, speedTimeUnit)}
          />
          <NumberStepper
            value={roundDisplayLength(mmToDisplay(entry.offset_mm, displayUnit), displayUnit)}
            onChange={(e) =>
              handleUpdate(
                i,
                'offset_mm',
                displayToMm(parseFloat(e.target.value) || 0, displayUnit),
              )
            }
            containerClassName="min-w-0 flex-1"
            className={`${dialogControlClassName} w-full text-right tabular-nums`}
            step={lengthStep(displayUnit, 0.01, 0.0005)}
          />
          <IconButton
            size="xs"
            icon={<X size={14} />}
            label={t('dialog.device_settings.remove_entry')}
            onClick={() => handleRemove(i)}
          />
        </div>
      ))}
      <DialogButton onClick={handleAdd}>{t('dialog.device_settings.add_entry')}</DialogButton>
    </div>
  );
}
