import { Button } from '../shared/Button';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { ChevronDown, ChevronRight } from '../../icons';
import type { GrblJogMode, MachineProfile, SerialDtrMode } from '../../types/machine';
import { Select } from '../shared/Select';

interface SerialAdvancedFieldsProps {
  profile: Pick<MachineProfile, 'serial_dtr_mode' | 'grbl_jog_mode'>;
  showGrblJogMode: boolean;
  onChangeDtrMode: (mode: SerialDtrMode) => void;
  onChangeGrblJogMode: (mode: GrblJogMode) => void;
}

export function SerialAdvancedFields({
  profile,
  showGrblJogMode,
  onChangeDtrMode,
  onChangeGrblJogMode,
}: SerialAdvancedFieldsProps) {
  const { t } = useTranslation();
  const [expanded, setExpanded] = useState(false);

  const dtrMode: SerialDtrMode = profile.serial_dtr_mode ?? 'auto';
  const jogMode: GrblJogMode = profile.grbl_jog_mode ?? 'auto';

  const dtrOptions = [
    { value: 'auto', label: t('dialog.device_settings.serial_dtr_auto') },
    { value: 'assert', label: t('dialog.device_settings.serial_dtr_assert') },
    { value: 'off', label: t('dialog.device_settings.serial_dtr_off') },
  ];

  const jogOptions = [
    { value: 'auto', label: t('dialog.device_settings.grbl_jog_auto') },
    { value: 'realtime_j', label: t('dialog.device_settings.grbl_jog_realtime_j') },
    { value: 'g91_fallback', label: t('dialog.device_settings.grbl_jog_g91_fallback') },
  ];

  return (
    <div
      className="mt-1 rounded-bb-control border border-bb-border/70 bg-bb-surface/50"
      data-testid="serial-advanced-section"
    >
      <Button tone="quiet"
        type="button"
        aria-expanded={expanded}
        data-testid="serial-advanced-toggle"
        onClick={() => setExpanded((open) => !open)}
        className="flex w-full items-center justify-between gap-2 px-2.5 py-1.5 text-left text-label font-medium text-bb-text-muted transition-colors hover:bg-bb-hover hover:text-bb-text"
      >
        <span className="flex items-center gap-1.5">
          {expanded ? <ChevronDown size={14} aria-hidden /> : <ChevronRight size={14} aria-hidden />}
          {t('dialog.device_settings.serial_advanced')}
        </span>
      </Button>
      {expanded && (
        <div
          className="space-y-1.5 border-t border-bb-border/70 px-2.5 py-2"
          data-testid="serial-advanced-fields"
        >
          <Select
            label={t('dialog.device_settings.serial_dtr_mode')}
            value={dtrMode}
            options={dtrOptions}
            onChange={(value) => onChangeDtrMode(value as SerialDtrMode)}
          />
          <p className="text-hint text-bb-text-muted">
            {t('dialog.device_settings.serial_dtr_help')}
          </p>
          {showGrblJogMode && (
            <>
              <Select
                label={t('dialog.device_settings.grbl_jog_mode')}
                value={jogMode}
                options={jogOptions}
                onChange={(value) => onChangeGrblJogMode(value as GrblJogMode)}
              />
              <p className="text-hint text-bb-text-muted">
                {t('dialog.device_settings.grbl_jog_help')}
              </p>
            </>
          )}
        </div>
      )}
    </div>
  );
}
