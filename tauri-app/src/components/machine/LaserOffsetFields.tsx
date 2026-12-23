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
  profile: Pick<MachineProfile, 'enable_laser_offset' | 'laser_offset_x' | 'laser_offset_y'> & {
    firmware_type?: string | null;
    preset_id?: string | null;
  };
  displayUnit: DisplayUnit;
  onChangeEnabled: (value: boolean) => void;
  onChangeX: (value: number) => void;
  onChangeY: (value: number) => void;
  onApplyPreset?: (enabled: boolean, xMm: number, yMm: number) => void;
}

const MAX_LASER_OFFSET_MM = 500;
const OFFSET_EPSILON_MM = 0.01;

interface XtoolD1PointerPreset {
  id: 'laser_spot' | 'crosshair_5w_10w_20w' | 'crosshair_pro_40w';
  labelKey:
    | 'dialog.device_settings.pointer_alignment_laser_spot'
    | 'dialog.device_settings.pointer_alignment_crosshair_standard'
    | 'dialog.device_settings.pointer_alignment_crosshair_pro_40w';
  enabled: boolean;
  xMm: number;
  yMm: number;
}

const XTOOL_D1_POINTER_PRESETS: readonly XtoolD1PointerPreset[] = [
  {
    id: 'laser_spot',
    labelKey: 'dialog.device_settings.pointer_alignment_laser_spot',
    enabled: false,
    xMm: 0,
    yMm: 0,
  },
  {
    id: 'crosshair_5w_10w_20w',
    labelKey: 'dialog.device_settings.pointer_alignment_crosshair_standard',
    enabled: true,
    xMm: -16,
    yMm: 0,
  },
  {
    id: 'crosshair_pro_40w',
    labelKey: 'dialog.device_settings.pointer_alignment_crosshair_pro_40w',
    enabled: true,
    xMm: 0,
    yMm: -21,
  },
];

function isXtoolD1Profile(profile: LaserOffsetFieldsProps['profile']): boolean {
  const firmware = profile.firmware_type?.toLowerCase() ?? '';
  if (firmware === 'xtool_d1' || firmware === 'xtool_d1_pro') {
    return true;
  }
  const presetId = profile.preset_id?.toLowerCase() ?? '';
  return (
    presetId === 'xtool_d1' ||
    presetId === 'xtool_d1_pro' ||
    presetId.startsWith('xtool_d1_')
  );
}

function isPresetActive(
  preset: XtoolD1PointerPreset,
  enabled: boolean,
  xMm: number,
  yMm: number,
): boolean {
  if (!preset.enabled) {
    return !enabled;
  }
  return (
    enabled &&
    Math.abs(xMm - preset.xMm) <= OFFSET_EPSILON_MM &&
    Math.abs(yMm - preset.yMm) <= OFFSET_EPSILON_MM
  );
}

export function LaserOffsetFields({
  profile,
  displayUnit,
  onChangeEnabled,
  onChangeX,
  onChangeY,
  onApplyPreset,
}: LaserOffsetFieldsProps) {
  const { t } = useTranslation();
  const enabled = profile.enable_laser_offset ?? false;
  const xMm = profile.laser_offset_x ?? 0;
  const yMm = profile.laser_offset_y ?? 0;
  const showXtoolD1Presets = isXtoolD1Profile(profile);

  const applyPreset = (preset: XtoolD1PointerPreset) => {
    if (onApplyPreset) {
      onApplyPreset(preset.enabled, preset.xMm, preset.yMm);
    } else {
      onChangeEnabled(preset.enabled);
      onChangeX(preset.xMm);
      onChangeY(preset.yMm);
    }
  };

  return (
    <div className="space-y-1.5" data-testid="laser-offset-fields">
      <Toggle
        label={t('dialog.device_settings.enable_laser_offset')}
        checked={enabled}
        onChange={onChangeEnabled}
        className="w-full"
        labelFirst
      />
      {showXtoolD1Presets && (
        <div
          className="space-y-1 rounded border border-bb-border/70 bg-bb-surface-subtle/60 p-2"
          data-testid="xtool-d1-pointer-presets"
        >
          <div className="text-micro font-medium text-bb-text-secondary">
            {t('dialog.device_settings.pointer_alignment_label')}
          </div>
          <div className="flex flex-wrap gap-1.5">
            {XTOOL_D1_POINTER_PRESETS.map((preset) => {
              const active = isPresetActive(preset, enabled, xMm, yMm);
              return (
                <button
                  key={preset.id}
                  type="button"
                  data-testid={`xtool-d1-pointer-preset-${preset.id}`}
                  aria-pressed={active}
                  onClick={() => applyPreset(preset)}
                  className={
                    active
                      ? 'rounded border border-bb-accent bg-bb-accent/15 px-2 py-0.5 text-micro font-medium text-bb-text-primary transition-colors'
                      : 'rounded border border-bb-border bg-bb-bg-elevated px-2 py-0.5 text-micro text-bb-text-secondary transition-colors hover:border-bb-border-strong hover:text-bb-text-primary'
                  }
                >
                  {t(preset.labelKey)}
                </button>
              );
            })}
          </div>
          <div className="text-hint text-bb-text-muted">
            {t('dialog.device_settings.pointer_alignment_ir_hint')}
          </div>
        </div>
      )}
      {enabled && (
        <>
          <NumberInput
            label={labelWithUnit(
              t('dialog.device_settings.laser_offset_x'),
              lengthUnitLabel(displayUnit),
            )}
            value={roundDisplayLength(
              mmToDisplay(xMm, displayUnit),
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
              mmToDisplay(yMm, displayUnit),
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
