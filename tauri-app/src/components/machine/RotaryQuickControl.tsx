import { useTranslation } from 'react-i18next';
import { TriangleAlert } from '../../icons';
import { ToggleSwitch } from '../shared/ToggleSwitch';
import { MACHINE_STATE_BANNER_TONE_CLASS } from './MachineStateBanner';
import type { MachineProfile } from '../../types/machine';
import {
  type DisplayUnit,
  lengthUnitLabel,
  mmToDisplay,
  roundDisplayLength,
} from '../../utils/lengthUnits';

interface RotaryQuickControlProps {
  profile: MachineProfile;
  displayUnit: DisplayUnit;
  disabled?: boolean;
  onToggle: (enabled: boolean) => void;
}

export function RotaryQuickControl({
  profile,
  displayUnit,
  disabled = false,
  onToggle,
}: RotaryQuickControlProps) {
  const { t } = useTranslation();
  const enabled = profile.rotary_enabled === true;
  const isRuida = profile.firmware_type?.trim().toLowerCase() === 'ruida';
  const axisLabel = (isRuida ? (profile.ruida_rotary_axis ?? 'y') : (profile.rotary_axis ?? 'y')).toUpperCase();
  const diameterMm = profile.rotary_object_diameter_mm ?? 75;
  const circumferenceMm = Math.PI * diameterMm;
  const unit = lengthUnitLabel(displayUnit);
  const formattedDiameter = roundDisplayLength(mmToDisplay(diameterMm, displayUnit), displayUnit);
  const formattedCircumference = roundDisplayLength(
    mmToDisplay(circumferenceMm, displayUnit),
    displayUnit,
  );
  const rotaryTypeLabel =
    (profile.rotary_type ?? 'roller') === 'chuck'
      ? t('dialog.device_settings.rotary_type_chuck')
      : t('dialog.device_settings.rotary_type_roller');

  if (enabled) {
    return (
      <div
        role="status"
        data-testid="rotary-active-pill"
        className={`flex items-center justify-between gap-2 rounded-[8px] px-2.5 py-2 text-label ${MACHINE_STATE_BANNER_TONE_CLASS.paused}`}
      >
        <div className="flex min-w-0 items-start gap-2">
          <TriangleAlert size={16} aria-hidden className="mt-px shrink-0" />
          <div className="min-w-0">
            <div className="font-semibold">{t('panels.machine.laser.rotary_active_pill')}</div>
            <div className="truncate text-hint opacity-90">
              {t('panels.machine.laser.rotary_active_summary', {
                type: rotaryTypeLabel,
                axis: axisLabel,
                diameter: formattedDiameter,
                circumference: formattedCircumference,
                unit,
              })}
            </div>
          </div>
        </div>
        <ToggleSwitch
          testId="rotary-quick-toggle"
          aria-label={t('panels.machine.laser.rotary_quick_toggle')}
          active
          disabled={disabled}
          onClick={() => onToggle(false)}
        />
      </div>
    );
  }

  return (
    <div
      data-testid="rotary-quick-row"
      className="flex min-h-8 items-center justify-between gap-3"
    >
      <span className="text-bb-text-muted">{t('panels.machine.laser.rotary_quick_toggle')}</span>
      <ToggleSwitch
        testId="rotary-quick-toggle"
        aria-label={t('panels.machine.laser.rotary_quick_toggle')}
        active={false}
        disabled={disabled}
        onClick={() => onToggle(true)}
      />
    </div>
  );
}
