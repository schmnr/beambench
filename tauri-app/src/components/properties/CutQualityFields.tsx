import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import type { VectorSettings } from '../../types/project';
import {
  type DisplayUnit,
  displayToMm,
  labelWithUnit,
  lengthStep,
  lengthUnitLabel,
  mmToDisplay,
  roundDisplayLength,
} from '../../utils/lengthUnits';
import { NumberInput } from '../shared/NumberInput';
import { Section } from '../shared/Panel';
import { Toggle } from '../shared/Toggle';

export const OVERCUT_MAX_MM = 10;
export const LEAD_LENGTH_MAX_MM = 50;
export const LEAD_ANGLE_MIN_DEG = 5;
export const LEAD_ANGLE_MAX_DEG = 180;
export const DEFAULT_LEAD_ANGLE_DEG = 45;
export const CUT_PAUSE_MAX_MS = 5000;
export const DOT_TIME_MIN_MS = 0.1;
export const DOT_TIME_MAX_MS = 5000;
export const DEFAULT_DOT_TIME_MS = 1;
export const DOT_SPACING_MIN_MM = 0.05;
export const DOT_SPACING_MAX_MM = 50;
export const DEFAULT_DOT_SPACING_MM = 0.5;

interface OvercutFieldProps {
  settings: VectorSettings;
  displayUnit: DisplayUnit;
  fieldWidthClassName?: string;
  onChange: (settings: VectorSettings) => void;
}

/** Compact Overcut (mm/in) control mounted directly alongside Kerf Offset. */
export function OvercutField({
  settings,
  displayUnit,
  fieldWidthClassName,
  onChange,
}: OvercutFieldProps) {
  const { t } = useTranslation();
  const unitLabel = lengthUnitLabel(displayUnit);

  return (
    <NumberInput
      commit="blur"
      label={labelWithUnit(t('panels.sub_layer_stack.overcut_mm'), unitLabel)}
      value={roundDisplayLength(mmToDisplay(settings.overcut_mm ?? 0, displayUnit), displayUnit)}
      onChange={(v) => {
        const clamped = Math.max(0, Math.min(OVERCUT_MAX_MM, displayToMm(v, displayUnit)));
        onChange({ ...settings, overcut_mm: clamped });
      }}
      min={0}
      max={mmToDisplay(OVERCUT_MAX_MM, displayUnit)}
      step={lengthStep(displayUnit, 0.1, 0.005)}
      inputWidthClassName={fieldWidthClassName}
      testId="cut-quality-overcut"
    />
  );
}

interface CutQualityFieldsProps {
  settings: VectorSettings;
  displayUnit: DisplayUnit;
  showCutThrough: boolean;
  showDotMode?: boolean;
  fieldWidthClassName?: string;
  onChange: (settings: VectorSettings) => void;
}

/**
 * Collapsible Lead-In / Lead-Out, Cut Through & Dot Mode controls for Line/Vector sub-layers.
 */
export function CutQualityFields({
  settings,
  displayUnit,
  showCutThrough,
  showDotMode = false,
  fieldWidthClassName,
  onChange,
}: CutQualityFieldsProps) {
  const { t } = useTranslation();
  const unitLabel = lengthUnitLabel(displayUnit);
  const leadInEnabled = settings.lead_in_enabled ?? false;
  const leadOutEnabled = settings.lead_out_enabled ?? false;
  const startPauseMs = settings.start_pause_ms ?? 0;
  const endPauseMs = settings.end_pause_ms ?? 0;
  const dotModeEnabled = settings.dot_mode_enabled ?? false;
  const dotTimeMs = settings.dot_time_ms ?? DEFAULT_DOT_TIME_MS;
  const dotSpacingMm = settings.dot_spacing_mm ?? DEFAULT_DOT_SPACING_MM;
  const hasConfigured =
    leadInEnabled ||
    leadOutEnabled ||
    (showCutThrough && (startPauseMs > 0 || endPauseMs > 0)) ||
    (showDotMode && dotModeEnabled);

  const [expanded, setExpanded] = useState(hasConfigured);
  const update = (patch: Partial<VectorSettings>) => onChange({ ...settings, ...patch });

  const title = showCutThrough
    ? t('panels.sub_layer_stack.cut_quality_section')
    : showDotMode
      ? `${t('panels.sub_layer_stack.lead_in_out_section')} · ${t('panels.sub_layer_stack.dot_mode')}`
      : t('panels.sub_layer_stack.lead_in_out_section');

  return (
    <Section
      title={title}
      headingLevel={5}
      expanded={expanded}
      onToggleExpanded={() => setExpanded((prev) => !prev)}
      hint={!expanded && hasConfigured ? t('panels.sub_layer_stack.cut_quality_active') : undefined}
      testId="cut-quality-section"
      className="px-0 py-1"
    >
      <div className="flex flex-col gap-2 pt-1">
        <Toggle
          label={t('panels.sub_layer_stack.lead_in')}
          checked={leadInEnabled}
          onChange={(checked) =>
            update({
              lead_in_enabled: checked,
              ...(checked && !(settings.lead_in_length_mm ?? 0) ? { lead_in_length_mm: 2 } : {}),
            })
          }
        />
        {leadInEnabled && (
          <div className="flex flex-col gap-1.5 pl-3">
            <NumberInput
              commit="blur"
              label={labelWithUnit(t('panels.sub_layer_stack.lead_in_length'), unitLabel)}
              value={roundDisplayLength(
                mmToDisplay(settings.lead_in_length_mm ?? 0, displayUnit),
                displayUnit,
              )}
              onChange={(v) =>
                update({
                  lead_in_length_mm: Math.max(
                    0,
                    Math.min(LEAD_LENGTH_MAX_MM, displayToMm(v, displayUnit)),
                  ),
                })
              }
              min={0}
              max={mmToDisplay(LEAD_LENGTH_MAX_MM, displayUnit)}
              step={lengthStep(displayUnit, 0.5, 0.02)}
              inputWidthClassName={fieldWidthClassName}
              testId="cut-quality-lead-in-length"
            />
            <NumberInput
              commit="blur"
              label={t('panels.sub_layer_stack.lead_in_angle')}
              value={settings.lead_in_angle_deg ?? DEFAULT_LEAD_ANGLE_DEG}
              onChange={(v) =>
                update({
                  lead_in_angle_deg: Math.max(
                    LEAD_ANGLE_MIN_DEG,
                    Math.min(LEAD_ANGLE_MAX_DEG, v),
                  ),
                })
              }
              min={LEAD_ANGLE_MIN_DEG}
              max={LEAD_ANGLE_MAX_DEG}
              step={5}
              inputWidthClassName={fieldWidthClassName}
              testId="cut-quality-lead-in-angle"
            />
            <Toggle
              label={t('panels.sub_layer_stack.lead_in_arc')}
              checked={settings.lead_in_arc ?? false}
              onChange={(lead_in_arc) => update({ lead_in_arc })}
            />
          </div>
        )}

        <Toggle
          label={t('panels.sub_layer_stack.lead_out')}
          checked={leadOutEnabled}
          onChange={(checked) =>
            update({
              lead_out_enabled: checked,
              ...(checked && !(settings.lead_out_length_mm ?? 0) ? { lead_out_length_mm: 2 } : {}),
            })
          }
        />
        {leadOutEnabled && (
          <div className="flex flex-col gap-1.5 pl-3">
            <NumberInput
              commit="blur"
              label={labelWithUnit(t('panels.sub_layer_stack.lead_out_length'), unitLabel)}
              value={roundDisplayLength(
                mmToDisplay(settings.lead_out_length_mm ?? 0, displayUnit),
                displayUnit,
              )}
              onChange={(v) =>
                update({
                  lead_out_length_mm: Math.max(
                    0,
                    Math.min(LEAD_LENGTH_MAX_MM, displayToMm(v, displayUnit)),
                  ),
                })
              }
              min={0}
              max={mmToDisplay(LEAD_LENGTH_MAX_MM, displayUnit)}
              step={lengthStep(displayUnit, 0.5, 0.02)}
              inputWidthClassName={fieldWidthClassName}
              testId="cut-quality-lead-out-length"
            />
            <NumberInput
              commit="blur"
              label={t('panels.sub_layer_stack.lead_out_angle')}
              value={settings.lead_out_angle_deg ?? DEFAULT_LEAD_ANGLE_DEG}
              onChange={(v) =>
                update({
                  lead_out_angle_deg: Math.max(
                    LEAD_ANGLE_MIN_DEG,
                    Math.min(LEAD_ANGLE_MAX_DEG, v),
                  ),
                })
              }
              min={LEAD_ANGLE_MIN_DEG}
              max={LEAD_ANGLE_MAX_DEG}
              step={5}
              inputWidthClassName={fieldWidthClassName}
              testId="cut-quality-lead-out-angle"
            />
          </div>
        )}

        {showCutThrough && (
          <div className="flex flex-col gap-1.5 pt-1">
            <NumberInput
              commit="blur"
              label={t('panels.sub_layer_stack.start_pause_ms')}
              value={startPauseMs}
              onChange={(v) =>
                update({
                  start_pause_ms: Math.max(0, Math.min(CUT_PAUSE_MAX_MS, Math.round(v))),
                })
              }
              min={0}
              max={CUT_PAUSE_MAX_MS}
              step={10}
              inputWidthClassName={fieldWidthClassName}
              testId="cut-quality-start-pause"
            />
            <NumberInput
              commit="blur"
              label={t('panels.sub_layer_stack.end_pause_ms')}
              value={endPauseMs}
              onChange={(v) =>
                update({
                  end_pause_ms: Math.max(0, Math.min(CUT_PAUSE_MAX_MS, Math.round(v))),
                })
              }
              min={0}
              max={CUT_PAUSE_MAX_MS}
              step={10}
              inputWidthClassName={fieldWidthClassName}
              testId="cut-quality-end-pause"
            />
          </div>
        )}

        {showDotMode && (
          <div className="flex flex-col gap-1.5 pt-1">
            <Toggle
              label={t('panels.sub_layer_stack.dot_mode')}
              checked={dotModeEnabled}
              onChange={(checked) =>
                update({
                  dot_mode_enabled: checked,
                  ...(checked ? { perforation_enabled: false } : {}),
                })
              }
            />
            {dotModeEnabled && (
              <div className="flex flex-col gap-1.5 pl-3">
                <NumberInput
                  commit="blur"
                  label={t('panels.sub_layer_stack.dot_time_ms')}
                  value={dotTimeMs}
                  onChange={(v) =>
                    update({
                      dot_time_ms: Math.max(
                        DOT_TIME_MIN_MS,
                        Math.min(DOT_TIME_MAX_MS, Math.round(v * 10) / 10),
                      ),
                    })
                  }
                  min={DOT_TIME_MIN_MS}
                  max={DOT_TIME_MAX_MS}
                  step={0.1}
                  inputWidthClassName={fieldWidthClassName}
                  testId="cut-quality-dot-time"
                />
                <NumberInput
                  commit="blur"
                  label={labelWithUnit(t('panels.sub_layer_stack.dot_spacing'), unitLabel)}
                  value={roundDisplayLength(mmToDisplay(dotSpacingMm, displayUnit), displayUnit)}
                  onChange={(v) =>
                    update({
                      dot_spacing_mm: Math.max(
                        DOT_SPACING_MIN_MM,
                        Math.min(DOT_SPACING_MAX_MM, displayToMm(v, displayUnit)),
                      ),
                    })
                  }
                  min={mmToDisplay(DOT_SPACING_MIN_MM, displayUnit)}
                  max={mmToDisplay(DOT_SPACING_MAX_MM, displayUnit)}
                  step={lengthStep(displayUnit, 0.05, 0.002)}
                  inputWidthClassName={fieldWidthClassName}
                  testId="cut-quality-dot-spacing"
                />
                <p
                  className="text-hint text-bb-text-muted"
                  data-testid="cut-quality-dot-mode-hint"
                >
                  {t('panels.sub_layer_stack.dot_mode_hint')}
                </p>
              </div>
            )}
          </div>
        )}
      </div>
    </Section>
  );
}
