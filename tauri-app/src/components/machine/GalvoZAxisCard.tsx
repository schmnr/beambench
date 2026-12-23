import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { ChevronDown, ChevronUp } from '../../icons';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import { machineService } from '../../services/machineService';
import { BSL_Z_MAX_DOWN_MM, type GalvoZAxisConfig } from '../../types/machine';
import { Select } from '../shared/Select';
import { ToolButton } from '../shared/ToolButton';
import { BSL_CARD, BSL_CARD_TITLE, BSL_READOUT } from './bslUi';

const Z_STEPS_MM = [0.1, 0.5, 1, 2, 5];

interface GalvoZAxisCardProps {
  zAxis: GalvoZAxisConfig;
  /** True for non-G3 BSL boards where `03 a0` moves downward only (<= 20 mm). */
  downwardOnly: boolean;
  ready: boolean;
}

/**
 * Compact motorized Z-axis jog card mounted strictly for JCZ and non-G3 BSL
 * galvo profiles when `galvo.z_axis.enabled` is true (never Gweike G3).
 */
export function GalvoZAxisCard({ zAxis, downwardOnly, ready }: GalvoZAxisCardProps) {
  const { t, i18n } = useTranslation();
  const [stepMm, setStepMm] = useState(1);
  const [offsetMm, setOffsetMm] = useState<number>(0);
  const [pending, setPending] = useState<'up' | 'down' | null>(null);
  const [error, setError] = useState('');

  const effectiveLimitMm = downwardOnly
    ? Math.min(zAxis.max_travel_mm, BSL_Z_MAX_DOWN_MM)
    : zAxis.max_travel_mm;

  const options = Z_STEPS_MM.filter((mm) => mm <= effectiveLimitMm + 1e-9).map((mm) => ({
    value: String(mm),
    label: `${mm.toLocaleString(i18n.language)} mm`,
  }));
  const validStep = options.some((option) => option.value === String(stepMm));
  const selectedStep = validStep ? stepMm : Number(options[0]?.value ?? 0.5);

  async function jog(direction: 'up' | 'down') {
    if (!ready || pending !== null) return;
    if (downwardOnly && direction === 'up') return;
    const delta = direction === 'up' ? selectedStep : -selectedStep;
    setPending(direction);
    setError('');
    try {
      const result = await machineService.moveGalvoZAxis(delta);
      if (result.offset_mm !== null) {
        setOffsetMm(result.offset_mm);
      } else if (result.completed) {
        setOffsetMm((prev) => prev + delta);
      }
    } catch (e) {
      setError(localizeBackendMessage(backendErrorMessage(e)));
    } finally {
      setPending(null);
    }
  }

  const title = t('panels.machine.laser.galvo_z_title');
  const formattedOffset = offsetMm.toLocaleString(i18n.language, {
    minimumFractionDigits: 2,
    maximumFractionDigits: 2,
    signDisplay: 'exceptZero',
  });
  const stepText = selectedStep.toLocaleString(i18n.language);
  const jogUp = () => void jog('up');
  const jogDown = () => void jog('down');

  return (
    <section className={BSL_CARD} aria-label={title} data-testid="galvo-z-axis-card">
      <div className="flex flex-wrap items-center justify-between gap-1.5">
        <h3 className={BSL_CARD_TITLE}>{title}</h3>
        <span role="status" className={BSL_READOUT} data-testid="galvo-z-offset-readout">
          {pending !== null ? '…' : `Z ${formattedOffset} mm`}
        </span>
      </div>

      <div className="flex flex-wrap items-center justify-between gap-1.5">
        <Select
          hideLabel
          label={t('panels.machine.jog.step_size_mm')}
          selectClassName="w-[5.5rem]"
          disabled={!ready || pending !== null || options.length === 0}
          options={options}
          value={String(selectedStep)}
          onChange={(value) => setStepMm(Number(value))}
        />
        <div className="flex items-center gap-1.5">
          {!downwardOnly && (
            <ToolButton
              label={t('panels.machine.laser.galvo_z_up')}
              hint={`${t('panels.machine.laser.galvo_z_up')} · ${stepText} mm`}
              icon={<ChevronUp size={16} aria-hidden />}
              busy={pending === 'up'}
              disabled={!ready || pending !== null || options.length === 0}
              onClick={jogUp}
            />
          )}
          <ToolButton
            label={t('panels.machine.laser.galvo_z_down')}
            hint={`${t('panels.machine.laser.galvo_z_down')} · ${stepText} mm`}
            icon={<ChevronDown size={16} aria-hidden />}
            busy={pending === 'down'}
            disabled={!ready || pending !== null || options.length === 0}
            onClick={jogDown}
          />
        </div>
      </div>

      {downwardOnly && (
        <p className="text-hint text-bb-text-muted" data-testid="galvo-z-downward-only-note">
          {t('panels.machine.laser.galvo_z_bsl_downward_only', {
            max: effectiveLimitMm.toLocaleString(i18n.language),
          })}
        </p>
      )}

      {error && (
        <p role="alert" className="text-bb-warning-fg" data-testid="galvo-z-error">
          {error}
        </p>
      )}
    </section>
  );
}
