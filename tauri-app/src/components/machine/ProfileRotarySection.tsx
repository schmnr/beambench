import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import type {
  ControllerModel,
  DeviceCapabilities,
  MachineProfile,
  SessionState,
} from '../../types/machine';
import type { machineCapabilities } from '../../utils/machineCapabilities';
import type { ProfileFieldUpdater } from '../../utils/profileDraft';
import { machineService } from '../../services/machineService';
import { backendErrorMessage } from '../../i18n/errors';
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
import { RuidaRotarySection } from '../dialogs/RuidaRotarySection';
import { Button } from '../shared/Button';
import { NumberInput } from '../shared/NumberInput';
import { Select } from '../shared/Select';
import { Toggle } from '../shared/Toggle';
import { Tooltip } from '../shared/Tooltip';

const ROTARY_TYPE_ROLLER = 'roller' as const;
const ROTARY_TYPE_CHUCK = 'chuck' as const;
const ROTARY_AXIS_X = 'x' as const;
const ROTARY_AXIS_Y = 'y' as const;
const ROTARY_AXIS_Z = 'z' as const;
const ROTARY_AXIS_A = 'a' as const;

const WARNING_BOX_CLASS =
  'rounded-bb-control border border-bb-warning-border bg-bb-warning-bg px-2.5 py-1.5 text-label text-bb-warning-fg';

interface ProfileRotarySectionProps {
  profile: MachineProfile;
  features: ReturnType<typeof machineCapabilities>;
  displayUnit: DisplayUnit;
  sessionState: SessionState;
  model: ControllerModel | null;
  runtime: Pick<DeviceCapabilities, 'can_pause_resume' | 'supports_rotary'> | null;
  updateField: ProfileFieldUpdater;
}

export function ProfileRotarySection({
  profile,
  features,
  displayUnit,
  sessionState,
  model,
  runtime,
  updateField,
}: ProfileRotarySectionProps) {
  const { t } = useTranslation();
  const [rotaryTurning, setRotaryTurning] = useState(false);
  const [rotaryTurnError, setRotaryTurnError] = useState<string | null>(null);

  if (!features.rotary && !profile.rotary_enabled) {
    return null;
  }

  const isRuida = features.ruida;
  const canTestGalvoRotary =
    features.galvoRotary &&
    sessionState === 'ready' &&
    (model === 'bsl' || model === 'jcz_lmc');
  const canTestGcodeRotary =
    !features.galvoRotary &&
    !isRuida &&
    !features.lihuiyu &&
    features.rotary &&
    sessionState === 'ready' &&
    runtime?.supports_rotary === true;

  const handleGalvoRotaryTestTurn = async (direction: 1 | -1) => {
    if (rotaryTurning) return;
    const spr = profile.galvo_rotary_steps_per_rotation ?? 3200;
    const steps = Math.round(spr) * direction;
    setRotaryTurning(true);
    setRotaryTurnError(null);
    try {
      await machineService.galvoRotaryTurn(steps, spr);
    } catch (error) {
      setRotaryTurnError(backendErrorMessage(error));
    } finally {
      setRotaryTurning(false);
    }
  };

  const handleGcodeRotaryTestTurn = async (direction: 1 | -1) => {
    if (rotaryTurning) return;
    setRotaryTurning(true);
    setRotaryTurnError(null);
    try {
      await machineService.gcodeRotaryTestTurn(direction, {
        axis: profile.rotary_axis ?? ROTARY_AXIS_Y,
        mmPerRotation: profile.rotary_mm_per_rotation ?? 50,
        reverseDirection: profile.rotary_reverse_direction ?? false,
      });
    } catch (error) {
      setRotaryTurnError(backendErrorMessage(error));
    } finally {
      setRotaryTurning(false);
    }
  };

  return (
    <DeviceSection testId="rotary-settings" title={t('dialog.device_settings.rotary_attachment')}>
      {isRuida ? (
        <RuidaRotarySection
          profile={profile}
          displayUnit={displayUnit}
          sessionState={sessionState}
          connectedToRuida={model === 'ruida'}
          updateField={updateField}
        />
      ) : (
        <>
          <Toggle
            label={t('dialog.device_settings.enable_rotary')}
            checked={profile.rotary_enabled ?? false}
            onChange={(v) => updateField('rotary_enabled', v)}
            className="w-full"
            labelFirst
          />
          {features.rotary && profile.rotary_enabled && (
            <>
              <div className={WARNING_BOX_CLASS}>
                {t(
                  features.galvoRotary
                    ? 'dialog.device_settings.galvo_rotary_safety'
                    : 'dialog.device_settings.rotary_safety',
                )}
              </div>
              <Select
                label={t('dialog.device_settings.rotary_type')}
                value={profile.rotary_type ?? ROTARY_TYPE_ROLLER}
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
              {features.galvoRotary ? (
                <>
                  <NumberInput
                    label={t('dialog.device_settings.galvo_rotary_steps_per_rotation')}
                    value={profile.galvo_rotary_steps_per_rotation ?? 3200}
                    onChange={(v) => updateField('galvo_rotary_steps_per_rotation', v)}
                    min={1}
                    step={100}
                  />
                  <NumberInput
                    label={labelWithUnit(
                      t('dialog.device_settings.galvo_rotary_strip_width'),
                      lengthUnitLabel(displayUnit),
                    )}
                    value={roundDisplayLength(
                      mmToDisplay(profile.galvo_rotary_strip_width_mm ?? 5, displayUnit),
                      displayUnit,
                    )}
                    onChange={(v) =>
                      updateField('galvo_rotary_strip_width_mm', displayToMm(v, displayUnit))
                    }
                    min={mmToDisplay(0.5, displayUnit)}
                    step={lengthStep(displayUnit, 0.5, 0.02)}
                  />
                  <Tooltip label={t('dialog.device_settings.galvo_rotary_overlap_hint')}>
                    <div>
                      <NumberInput
                        testId="device-galvo-rotary-overlap"
                        label={labelWithUnit(
                          t('dialog.device_settings.galvo_rotary_overlap'),
                          lengthUnitLabel(displayUnit),
                        )}
                        value={roundDisplayLength(
                          mmToDisplay(profile.galvo_rotary_overlap_mm ?? 0, displayUnit),
                          displayUnit,
                        )}
                        onChange={(v) =>
                          updateField(
                            'galvo_rotary_overlap_mm',
                            Math.min(2, Math.max(0, displayToMm(v, displayUnit))),
                          )
                        }
                        min={0}
                        max={roundDisplayLength(mmToDisplay(2, displayUnit), displayUnit)}
                        step={lengthStep(displayUnit, 0.02, 0.001)}
                      />
                    </div>
                  </Tooltip>
                  <Toggle
                    testId="device-galvo-rotary-whole-shapes"
                    label={t('dialog.device_settings.galvo_rotary_run_whole_shapes')}
                    checked={profile.galvo_rotary_run_whole_shapes ?? false}
                    onChange={(v) => updateField('galvo_rotary_run_whole_shapes', v)}
                    className="w-full"
                    labelFirst
                  />
                  {profile.galvo_rotary_run_whole_shapes && (
                    <NumberInput
                      testId="device-galvo-rotary-max-shape-size"
                      label={labelWithUnit(
                        t('dialog.device_settings.galvo_rotary_max_shape_size'),
                        lengthUnitLabel(displayUnit),
                      )}
                      value={roundDisplayLength(
                        mmToDisplay(
                          profile.galvo_rotary_max_shape_size_mm &&
                            profile.galvo_rotary_max_shape_size_mm > 0
                            ? profile.galvo_rotary_max_shape_size_mm
                            : (profile.galvo_rotary_strip_width_mm ?? 5),
                          displayUnit,
                        ),
                        displayUnit,
                      )}
                      onChange={(v) =>
                        updateField(
                          'galvo_rotary_max_shape_size_mm',
                          Math.max(0, displayToMm(v, displayUnit)),
                        )
                      }
                      min={0}
                      step={lengthStep(displayUnit, 0.5, 0.02)}
                    />
                  )}
                </>
              ) : (
                <>
                  <Select
                    label={t('dialog.device_settings.rotary_axis')}
                    value={profile.rotary_axis ?? ROTARY_AXIS_Y}
                    options={[
                      { value: ROTARY_AXIS_X, label: t('dialog.device_settings.rotary_axis_x') },
                      { value: ROTARY_AXIS_Y, label: t('dialog.device_settings.rotary_axis_y') },
                      { value: ROTARY_AXIS_Z, label: t('dialog.device_settings.rotary_axis_z') },
                      ...(features.rotaryAxisA || profile.rotary_axis === ROTARY_AXIS_A
                        ? [
                            {
                              value: ROTARY_AXIS_A,
                              label: t('dialog.device_settings.rotary_axis_a'),
                            },
                          ]
                        : []),
                    ]}
                    onChange={(v) => updateField('rotary_axis', v as MachineProfile['rotary_axis'])}
                  />
                  <NumberInput
                    label={labelWithUnit(
                      t('dialog.device_settings.rotary_mm_per_rotation'),
                      lengthUnitLabel(displayUnit),
                    )}
                    value={roundDisplayLength(
                      mmToDisplay(profile.rotary_mm_per_rotation ?? 50, displayUnit),
                      displayUnit,
                    )}
                    onChange={(v) =>
                      updateField('rotary_mm_per_rotation', displayToMm(v, displayUnit))
                    }
                    min={mmToDisplay(0.001, displayUnit)}
                    step={lengthStep(displayUnit, 0.1, 0.005)}
                  />
                </>
              )}
              {(profile.rotary_type ?? ROTARY_TYPE_ROLLER) === ROTARY_TYPE_ROLLER && (
                <NumberInput
                  label={labelWithUnit(
                    t('dialog.device_settings.rotary_roller_diameter'),
                    lengthUnitLabel(displayUnit),
                  )}
                  value={roundDisplayLength(
                    mmToDisplay(profile.rotary_roller_diameter_mm ?? 16, displayUnit),
                    displayUnit,
                  )}
                  onChange={(v) =>
                    updateField('rotary_roller_diameter_mm', displayToMm(v, displayUnit))
                  }
                  min={mmToDisplay(0.001, displayUnit)}
                  step={lengthStep(displayUnit, 0.1, 0.005)}
                />
              )}
              <NumberInput
                label={labelWithUnit(
                  t('dialog.device_settings.rotary_object_diameter'),
                  lengthUnitLabel(displayUnit),
                )}
                value={roundDisplayLength(
                  mmToDisplay(profile.rotary_object_diameter_mm ?? 75, displayUnit),
                  displayUnit,
                )}
                onChange={(v) =>
                  updateField('rotary_object_diameter_mm', displayToMm(v, displayUnit))
                }
                min={mmToDisplay(0.001, displayUnit)}
                step={lengthStep(displayUnit, 0.1, 0.005)}
              />
              <div className="text-hint text-bb-text-muted">
                {t('dialog.device_settings.rotary_circumference', {
                  value: roundDisplayLength(
                    mmToDisplay(
                      Math.PI * (profile.rotary_object_diameter_mm ?? 75),
                      displayUnit,
                    ),
                    displayUnit,
                  ),
                  unit: lengthUnitLabel(displayUnit),
                })}
              </div>
              {features.galvoRotary && (
                <Toggle
                  label={t('dialog.device_settings.galvo_rotary_front_to_back')}
                  checked={profile.galvo_rotary_front_to_back ?? false}
                  onChange={(v) => updateField('galvo_rotary_front_to_back', v)}
                  className="w-full"
                  labelFirst
                />
              )}
              <Toggle
                label={t('dialog.device_settings.rotary_reverse')}
                checked={profile.rotary_reverse_direction ?? false}
                onChange={(v) => updateField('rotary_reverse_direction', v)}
                className="w-full"
                labelFirst
              />
              {!features.galvoRotary && (profile.rotary_axis ?? ROTARY_AXIS_Y) === ROTARY_AXIS_Z && (
                <div className="text-hint text-bb-text-muted">
                  {t('dialog.device_settings.rotary_z_note')}
                </div>
              )}
              {(canTestGalvoRotary || canTestGcodeRotary) && (
                <div className="space-y-1 pt-1" data-testid="rotary-test-turn-controls">
                  <div className="flex gap-1.5">
                    <Button
                      size="compact"
                      data-testid="rotary-test-turn-forward"
                      disabled={rotaryTurning}
                      onClick={() =>
                        void (canTestGalvoRotary
                          ? handleGalvoRotaryTestTurn(1)
                          : handleGcodeRotaryTestTurn(1))
                      }
                    >
                      {t('dialog.device_settings.galvo_rotary_test_turn')}
                    </Button>
                    <Button
                      size="compact"
                      data-testid="rotary-test-turn-reverse"
                      disabled={rotaryTurning}
                      onClick={() =>
                        void (canTestGalvoRotary
                          ? handleGalvoRotaryTestTurn(-1)
                          : handleGcodeRotaryTestTurn(-1))
                      }
                    >
                      {t('dialog.device_settings.galvo_rotary_test_reverse')}
                    </Button>
                  </div>
                  {rotaryTurnError && (
                    <div className="text-hint text-bb-error">{rotaryTurnError}</div>
                  )}
                </div>
              )}
            </>
          )}
        </>
      )}
    </DeviceSection>
  );
}
