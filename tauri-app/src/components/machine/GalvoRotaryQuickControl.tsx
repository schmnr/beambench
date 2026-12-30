import { hasUvSource } from '../../utils/galvoSource';
import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { RotateCw, Scan, Square, TriangleAlert } from '../../icons';
import { backendErrorMessage, localizeBackendMessage } from '../../i18n/errors';
import { machineService } from '../../services/machineService';
import { startPointerFrame } from '../../stores/machineStore';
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
import { Button } from '../shared/Button';
import { NumberInput } from '../shared/NumberInput';
import { ToggleSwitch } from '../shared/ToggleSwitch';
import { Tooltip } from '../shared/Tooltip';
import { BSL_CARD, BSL_CARD_TITLE } from './bslUi';
import { MACHINE_STATE_BANNER_TONE_CLASS } from './MachineStateBanner';

const FIELD_WIDTH = 'w-20';
const MAX_OVERLAP_MM = 2;

interface GalvoRotaryQuickControlProps {
  profile: MachineProfile;
  displayUnit: DisplayUnit;
  connected: boolean;
  ready: boolean;
  framing: boolean;
  disabled?: boolean;
  onSaveProfile(profile: MachineProfile): void;
  onFrameStarted?(progress: Awaited<ReturnType<typeof machineService.frameGalvoRotaryCenterline>>): void;
  onStopFrame(): Promise<void>;
}

/**
 * Compact rotary control card for BSL and JCZ galvo machines in the Laser panel:
 * arming toggle + amber active banner, quick diameter / strip width / overlap edits,
 * 1-turn test, and red-dot centerline framing ("Show").
 */
export function GalvoRotaryQuickControl({
  profile,
  displayUnit,
  connected,
  ready,
  framing,
  disabled = false,
  onSaveProfile,
  onFrameStarted,
  onStopFrame,
}: GalvoRotaryQuickControlProps) {
  const { t } = useTranslation();
  const [busy, setBusy] = useState<'turn' | 'frame' | null>(null);
  const [error, setError] = useState('');

  const enabled = profile.rotary_enabled === true;
  const unit = lengthUnitLabel(displayUnit);
  const diameterMm = profile.rotary_object_diameter_mm ?? 75;
  const circumferenceMm = Math.PI * diameterMm;
  const stripWidthMm = profile.galvo_rotary_strip_width_mm ?? 5;
  const overlapMm = profile.galvo_rotary_overlap_mm ?? 0;
  const spr = profile.galvo_rotary_steps_per_rotation ?? 3200;
  const rotaryTypeLabel =
    (profile.rotary_type ?? 'roller') === 'chuck'
      ? t('dialog.device_settings.rotary_type_chuck')
      : t('dialog.device_settings.rotary_type_roller');

  const fieldSpanMm = profile.galvo
    ? profile.galvo_rotary_front_to_back
      ? profile.galvo.field_width_mm
      : profile.galvo.field_height_mm
    : 200;

  const formattedDiameter = roundDisplayLength(mmToDisplay(diameterMm, displayUnit), displayUnit);
  const formattedCircumference = roundDisplayLength(
    mmToDisplay(circumferenceMm, displayUnit),
    displayUnit,
  );

  async function handleTestTurn(direction: 1 | -1) {
    if (!connected || !ready || busy !== null || framing) return;
    setBusy('turn');
    setError('');
    try {
      const steps = Math.round(spr) * direction;
      await machineService.galvoRotaryTurn(steps, spr);
    } catch (e) {
      setError(localizeBackendMessage(backendErrorMessage(e)));
    } finally {
      setBusy(null);
    }
  }

  async function handleFrameCenterline() {
    if (!connected || busy !== null) return;
    setError('');
    if (framing) {
      setBusy('frame');
      try {
        await onStopFrame();
      } catch (e) {
        setError(localizeBackendMessage(backendErrorMessage(e)));
      } finally {
        setBusy(null);
      }
      return;
    }
    if (!ready) return;
    setBusy('frame');
    try {
      const progress = await startPointerFrame('rotary', () => machineService.frameGalvoRotaryCenterline());
      if (progress !== undefined) onFrameStarted?.(progress);
    } catch (e) {
      setError(localizeBackendMessage(backendErrorMessage(e)));
    } finally {
      setBusy(null);
    }
  }

  const title = t('panels.machine.laser.galvo_rotary_title');

  if (!enabled) {
    return (
      <section className={BSL_CARD} aria-label={title} data-testid="galvo-rotary-quick-card">
        <div className="flex items-center justify-between gap-2">
          <h3 className={BSL_CARD_TITLE}>{title}</h3>
          <ToggleSwitch
            testId="galvo-rotary-quick-toggle"
            aria-label={t('panels.machine.laser.rotary_quick_toggle')}
            active={false}
            disabled={disabled}
            onClick={() => onSaveProfile({ ...profile, rotary_enabled: true })}
          />
        </div>
      </section>
    );
  }

  const canAct = connected && ready && !disabled && busy === null && !framing;

  return (
    <section className={BSL_CARD} aria-label={title} data-testid="galvo-rotary-quick-card">
      <div
        role="status"
        data-testid="galvo-rotary-active-banner"
        className={`flex items-center justify-between gap-2 rounded-bb-control px-2.5 py-2 text-label ${MACHINE_STATE_BANNER_TONE_CLASS.paused}`}
      >
        <div className="flex min-w-0 items-start gap-2">
          <TriangleAlert size={16} aria-hidden className="mt-px shrink-0" />
          <div className="min-w-0">
            <div className="font-semibold">{t('panels.machine.laser.rotary_active_pill')}</div>
            <div className="truncate text-hint opacity-90">
              {`${rotaryTypeLabel} · Ø ${formattedDiameter} ${unit} (${formattedCircumference} ${unit})`}
            </div>
          </div>
        </div>
        <ToggleSwitch
          testId="galvo-rotary-quick-toggle"
          aria-label={t('panels.machine.laser.rotary_quick_toggle')}
          active
          disabled={disabled || busy !== null || framing}
          onClick={() => onSaveProfile({ ...profile, rotary_enabled: false })}
        />
      </div>

      <div className="flex flex-col gap-1.5">
        <NumberInput
          commit="blur"
          wrapLabel
          testId="galvo-rotary-diameter-input"
          label={labelWithUnit(t('dialog.device_settings.rotary_object_diameter'), unit)}
          value={formattedDiameter}
          min={mmToDisplay(0.5, displayUnit)}
          step={lengthStep(displayUnit, 0.5, 0.02)}
          disabled={disabled || framing}
          inputWidthClassName={FIELD_WIDTH}
          onChange={(v) =>
            onSaveProfile({
              ...profile,
              rotary_object_diameter_mm: Math.max(0.5, displayToMm(v, displayUnit)),
            })
          }
        />
        <NumberInput
          commit="blur"
          wrapLabel
          testId="galvo-rotary-strip-width-input"
          label={labelWithUnit(t('dialog.device_settings.galvo_rotary_strip_width'), unit)}
          value={roundDisplayLength(mmToDisplay(stripWidthMm, displayUnit), displayUnit)}
          min={mmToDisplay(0.5, displayUnit)}
          max={roundDisplayLength(mmToDisplay(fieldSpanMm, displayUnit), displayUnit)}
          step={lengthStep(displayUnit, 0.5, 0.02)}
          disabled={disabled || framing}
          inputWidthClassName={FIELD_WIDTH}
          onChange={(v) =>
            onSaveProfile({
              ...profile,
              galvo_rotary_strip_width_mm: Math.min(
                fieldSpanMm,
                Math.max(0.5, displayToMm(v, displayUnit)),
              ),
            })
          }
        />
        <Tooltip label={t('dialog.device_settings.galvo_rotary_overlap_hint')}>
          <div>
            <NumberInput
              commit="blur"
              wrapLabel
              testId="galvo-rotary-overlap-input"
              label={labelWithUnit(t('dialog.device_settings.galvo_rotary_overlap'), unit)}
              value={roundDisplayLength(mmToDisplay(overlapMm, displayUnit), displayUnit)}
              min={0}
              max={roundDisplayLength(mmToDisplay(MAX_OVERLAP_MM, displayUnit), displayUnit)}
              step={lengthStep(displayUnit, 0.02, 0.001)}
              disabled={disabled || framing}
              inputWidthClassName={FIELD_WIDTH}
              onChange={(v) =>
                onSaveProfile({
                  ...profile,
                  galvo_rotary_overlap_mm: Math.min(
                    MAX_OVERLAP_MM,
                    Math.max(0, displayToMm(v, displayUnit)),
                  ),
                })
              }
            />
          </div>
        </Tooltip>
      </div>

      <div className="flex flex-wrap gap-1.5">
        <Tooltip label={t('panels.machine.laser.galvo_rotary_frame_centerline_hint')}>
          <div className="flex-1">
            <Button
              size="compact"
              fill
              data-testid="galvo-rotary-frame-centerline"
              icon={framing ? <Square size={14} aria-hidden /> : <Scan size={14} aria-hidden />}
              disabled={!connected || busy !== null || (!framing && (!ready || disabled || hasUvSource(profile.galvo)))}
              onClick={() => void handleFrameCenterline()}
            >
              {framing
                ? t('panels.machine.laser.finish_framing')
                : t('panels.machine.laser.galvo_rotary_frame_centerline')}
            </Button>
          </div>
        </Tooltip>
        <Button
          size="compact"
          data-testid="galvo-rotary-test-turn"
          icon={<RotateCw size={14} aria-hidden />}
          disabled={!canAct}
          onClick={() => void handleTestTurn(1)}
        >
          {t('panels.machine.laser.galvo_rotary_quick_test')}
        </Button>
      </div>

      {error && (
        <p role="alert" className="text-bb-warning-fg" data-testid="galvo-rotary-error">
          {error}
        </p>
      )}
    </section>
  );
}
