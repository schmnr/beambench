import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Button } from '../shared/Button';
import { DialogNotice, DIALOG_TONE } from '../shared/DialogPrimitives';
import { NumberInput } from '../shared/NumberInput';
import { Select } from '../shared/Select';
import { Toggle } from '../shared/Toggle';
import { machineService } from '../../services/machineService';
import type {
  MachineProfile,
  RuidaRotaryApplyResult,
  RuidaRotaryAxis,
  SessionState,
} from '../../types/machine';
import { backendErrorMessage } from '../../i18n/errors';
import {
  type DisplayUnit,
  displayToMm,
  lengthStep,
  lengthUnitLabel,
  mmToDisplay,
  roundDisplayLength,
} from '../../utils/lengthUnits';

const ROTARY_TYPE_ROLLER = 'roller' as const;
const ROTARY_TYPE_CHUCK = 'chuck' as const;
const RUIDA_AXIS_Y = 'y' as const;
const RUIDA_AXIS_U = 'u' as const;

function labelWithUnit(label: string, unit: string): string {
  return `${label} (${unit})`;
}

interface RuidaRotarySectionProps {
  profile: MachineProfile;
  displayUnit: DisplayUnit;
  sessionState: SessionState;
  connectedToRuida: boolean;
  updateField: <K extends keyof MachineProfile>(key: K, value: MachineProfile[K]) => void;
}

/**
 * Ruida DSP Rotary Setup section mounted inside Device Settings (MachineTab)
 * exclusively for Ruida profiles. Configures Y vs U axis routing, steps per
 * rotation, roller/chuck diameters, EEPROM Apply & Verify, laser-off Test 360°,
 * and displays the Power-Cycle & Esc-Homing checklist banner.
 */
export function RuidaRotarySection({
  profile,
  displayUnit,
  sessionState,
  connectedToRuida,
  updateField,
}: RuidaRotarySectionProps) {
  const { t } = useTranslation();
  const [applying, setApplying] = useState(false);
  const [testing, setTesting] = useState(false);
  const [applyResult, setApplyResult] = useState<RuidaRotaryApplyResult | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [testDone, setTestDone] = useState(false);

  const enabled = profile.rotary_enabled === true;
  const rotaryType = profile.rotary_type ?? ROTARY_TYPE_ROLLER;
  const axis: RuidaRotaryAxis = profile.ruida_rotary_axis ?? 'y';
  const stepsPerRotation = profile.ruida_rotary_steps_per_rotation ?? 10000;
  const rollerDiameterMm = profile.rotary_roller_diameter_mm ?? 16;
  const objectDiameterMm = profile.rotary_object_diameter_mm ?? 75;
  const reverseDirection = profile.rotary_reverse_direction ?? false;
  const unit = lengthUnitLabel(displayUnit);

  const canTalkToController = connectedToRuida && sessionState === 'ready';
  const busy = applying || testing;

  const draft = JSON.stringify([
    profile.id,
    enabled,
    axis,
    rotaryType,
    stepsPerRotation,
    rollerDiameterMm,
    objectDiameterMm,
    canTalkToController,
  ]);
  const [verifiedDraft, setVerifiedDraft] = useState<string | null>(null);
  useEffect(() => {
    setVerifiedDraft(null);
    setApplyResult(null);
  }, [draft]);
  // The host chooses test direction. Changing it leaves EEPROM untouched.
  useEffect(() => {
    setTestDone(false);
    setActionError(null);
  }, [draft, reverseDirection]);
  const verified =
    canTalkToController &&
    verifiedDraft === draft &&
    applyResult?.verified &&
    applyResult.enabled === enabled;

  const handleApplyAndVerify = async () => {
    if (!canTalkToController || busy) return;
    setApplying(true);
    setActionError(null);
    setApplyResult(null);
    try {
      const result = await machineService.ruidaApplyRotarySettings({
        enabled,
        axis,
        rotary_type: rotaryType,
        steps_per_rotation: Math.max(1, Math.round(stepsPerRotation)),
        roller_diameter_mm: rollerDiameterMm,
        object_diameter_mm: objectDiameterMm,
      });
      setVerifiedDraft(draft);
      setApplyResult(result);
    } catch (error) {
      setActionError(backendErrorMessage(error));
    } finally {
      setApplying(false);
    }
  };

  const handleTest360 = async () => {
    if (!enabled || !verified || busy) return;
    setTesting(true);
    setActionError(null);
    setTestDone(false);
    try {
      await machineService.ruidaRotaryTestTurn({
        steps_per_rotation: Math.max(1, Math.round(stepsPerRotation)),
        axis,
        rotary_type: rotaryType,
        roller_diameter_mm: rollerDiameterMm,
        object_diameter_mm: objectDiameterMm,
        reverse_direction: reverseDirection,
      });
      setTestDone(true);
    } catch (error) {
      setActionError(backendErrorMessage(error));
    } finally {
      setTesting(false);
    }
  };

  return (
    <div className="space-y-2" data-testid="ruida-rotary-section">
      <Toggle
        testId="ruida-rotary-enable-toggle"
        label={t('dialog.device_settings.enable_rotary')}
        checked={enabled}
        onChange={(v) => updateField('rotary_enabled', v)}
        className="w-full"
        labelFirst
      />

      {enabled && (
        <>
          <DialogNotice
            tone={DIALOG_TONE.warning}
            role="status"
            testId="ruida-rotary-checklist-banner"
          >
            <div className="font-semibold">
              {t('dialog.device_settings.ruida_rotary_checklist_title')}
            </div>
            <ul className="mt-1 list-disc space-y-0.5 pl-4">
              <li>{t('dialog.device_settings.ruida_rotary_checklist_power_cycle')}</li>
              <li>
                {axis === 'y'
                  ? t('dialog.device_settings.ruida_rotary_checklist_esc_y')
                  : t('dialog.device_settings.ruida_rotary_checklist_u_axis')}
              </li>
              <li>{t('dialog.device_settings.ruida_rotary_checklist_current_position')}</li>
            </ul>
          </DialogNotice>

          <Select
            testId="ruida-rotary-axis-select"
            label={t('dialog.device_settings.ruida_rotary_axis')}
            value={axis}
            options={[
              {
                value: RUIDA_AXIS_Y,
                label: t('dialog.device_settings.ruida_rotary_axis_y'),
              },
              {
                value: RUIDA_AXIS_U,
                label: t('dialog.device_settings.ruida_rotary_axis_u'),
              },
            ]}
            onChange={(v) => updateField('ruida_rotary_axis', v as RuidaRotaryAxis)}
          />

          <Select
            testId="ruida-rotary-type-select"
            label={t('dialog.device_settings.rotary_type')}
            value={rotaryType}
            options={[
              {
                value: ROTARY_TYPE_ROLLER,
                label: t('dialog.device_settings.rotary_type_roller'),
              },
              {
                value: ROTARY_TYPE_CHUCK,
                label: t('dialog.device_settings.rotary_type_chuck'),
              },
            ]}
            onChange={(v) => updateField('rotary_type', v as 'roller' | 'chuck')}
          />

          <NumberInput
            testId="ruida-rotary-steps-input"
            label={t('dialog.device_settings.ruida_rotary_steps_per_rotation')}
            value={stepsPerRotation}
            onChange={(v) =>
              updateField(
                'ruida_rotary_steps_per_rotation',
                Math.min(1_000_000, Math.max(1, Math.round(v))),
              )
            }
            min={1}
            max={1_000_000}
            step={100}
          />

          {rotaryType === ROTARY_TYPE_ROLLER && (
            <NumberInput
              testId="ruida-rotary-roller-diameter"
              label={labelWithUnit(t('dialog.device_settings.rotary_roller_diameter'), unit)}
              value={roundDisplayLength(mmToDisplay(rollerDiameterMm, displayUnit), displayUnit)}
              onChange={(v) =>
                updateField('rotary_roller_diameter_mm', displayToMm(v, displayUnit))
              }
              min={mmToDisplay(0.001, displayUnit)}
              step={lengthStep(displayUnit, 0.1, 0.005)}
            />
          )}

          <NumberInput
            testId="ruida-rotary-object-diameter"
            label={labelWithUnit(t('dialog.device_settings.rotary_object_diameter'), unit)}
            value={roundDisplayLength(mmToDisplay(objectDiameterMm, displayUnit), displayUnit)}
            onChange={(v) => updateField('rotary_object_diameter_mm', displayToMm(v, displayUnit))}
            min={mmToDisplay(0.001, displayUnit)}
            step={lengthStep(displayUnit, 0.1, 0.005)}
          />

          <div className="text-hint text-bb-text-muted">
            {t('dialog.device_settings.rotary_circumference', {
              value: roundDisplayLength(
                mmToDisplay(Math.PI * objectDiameterMm, displayUnit),
                displayUnit,
              ),
              unit,
            })}
          </div>

          <Toggle
            testId="ruida-rotary-reverse-toggle"
            label={t('dialog.device_settings.ruida_reverse_test_turn')}
            checked={reverseDirection}
            disabled={busy}
            onChange={(v) => updateField('rotary_reverse_direction', v)}
            className="w-full"
            labelFirst
          />
        </>
      )}
      <div className="space-y-1.5 pt-1" data-testid="ruida-rotary-actions">
        <div className="flex flex-wrap gap-1.5">
          <Button
            size="compact"
            tone="primary"
            data-testid="ruida-rotary-apply-verify"
            disabled={!canTalkToController || busy}
            onClick={() => void handleApplyAndVerify()}
          >
            {applying
              ? t('dialog.device_settings.ruida_rotary_applying')
              : t('dialog.device_settings.ruida_rotary_apply_verify')}
          </Button>
          <Button
            size="compact"
            data-testid="ruida-rotary-test-360"
            disabled={!enabled || !verified || busy}
            onClick={() => void handleTest360()}
          >
            {testing
              ? t('dialog.device_settings.ruida_rotary_testing')
              : t('dialog.device_settings.ruida_rotary_test_360')}
          </Button>
        </div>

        {!canTalkToController && (
          <div className="text-hint text-bb-text-muted" data-testid="ruida-rotary-connect-hint">
            {t('dialog.device_settings.ruida_rotary_connect_hint')}
          </div>
        )}

        {verified && applyResult && (
          <DialogNotice
            tone={DIALOG_TONE.success}
            role="status"
            testId="ruida-rotary-verified-notice"
          >
            {!enabled
              ? t('dialog.device_settings.ruida_rotary_disabled_verified')
              : t('dialog.device_settings.ruida_rotary_verified_summary', {
                  axis: applyResult.axis.toUpperCase(),
                  steps: applyResult.steps_per_rotation,
                  diameter: roundDisplayLength(
                    mmToDisplay(applyResult.diameter_mm, displayUnit),
                    displayUnit,
                  ),
                  unit,
                })}
          </DialogNotice>
        )}

        {testDone && (
          <div className="text-hint text-bb-success-fg" data-testid="ruida-rotary-test-done">
            {t('dialog.device_settings.ruida_rotary_test_done', {
              axis: axis.toUpperCase(),
            })}
          </div>
        )}

        {actionError && (
          <div className="text-hint text-bb-error" role="alert" data-testid="ruida-rotary-error">
            {actionError}
          </div>
        )}
      </div>
    </div>
  );
}
