import { useTranslation } from 'react-i18next';

import type { GalvoProfileSettings, MaterialTestSettings } from '../../types/machine';
import { Button } from '../shared/Button';
import { frequencySpeedGridPreset, mopaColorGridPreset } from './galvoTestDefaults';

interface MaterialTestGalvoPresetsProps {
  galvo: GalvoProfileSettings | null | undefined;
  profileMaxPower?: number;
  settings: MaterialTestSettings;
  onApply: (next: MaterialTestSettings) => void;
}

/**
 * Capability-gated 1-click galvo Material Test preset chips.
 *
 * Hidden on non-galvo profiles; the MOPA Color Grid (Frequency × Q-Pulse) chip
 * is shown only when the selected source supports adjustable pulse widths.
 */
export function MaterialTestGalvoPresets({
  galvo,
  profileMaxPower,
  settings,
  onApply,
}: MaterialTestGalvoPresetsProps) {
  const { t } = useTranslation();
  if (!galvo) return null;

  const mopaColor = mopaColorGridPreset(settings, galvo, profileMaxPower);
  const freqSpeed = frequencySpeedGridPreset(settings, galvo, profileMaxPower);
  if (!mopaColor && !freqSpeed) return null;

  const x = settings.x_axis.param;
  const y = settings.y_axis.param;
  const isMopaColorActive =
    (x === 'frequency' && y === 'pulse_width') || (x === 'pulse_width' && y === 'frequency');
  const isFreqSpeedActive =
    (x === 'frequency' && y === 'speed') || (x === 'speed' && y === 'frequency');

  return (
    <div
      className="flex flex-wrap items-center gap-2 rounded-bb-control border border-bb-border px-2.5 py-1.5"
      data-testid="qt-material-galvo-presets"
    >
      <span className="text-label text-bb-text-muted">
        {t('dialog.material_test.galvo_presets')}
      </span>
      {mopaColor && (
        <Button
          tone={isMopaColorActive ? 'tint' : 'default'}
          aria-pressed={isMopaColorActive}
          data-testid="qt-material-preset-mopa-color"
          onClick={() => onApply(mopaColor)}
        >
          {t('dialog.material_test.preset_mopa_color')}
        </Button>
      )}
      {freqSpeed && (
        <Button
          tone={isFreqSpeedActive ? 'tint' : 'default'}
          aria-pressed={isFreqSpeedActive}
          data-testid="qt-material-preset-freq-speed"
          onClick={() => onApply(freqSpeed)}
        >
          {t('dialog.material_test.preset_freq_speed')}
        </Button>
      )}
    </div>
  );
}
